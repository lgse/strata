// SPDX-License-Identifier: MIT

use rune::{
    Cx, El, ElementInfo, Env, Key, KeyEvent, Mods, Runtime, ScrollSpec, TextEdit, Tx, col, el, row,
    text, text_input,
};
use strata_kit::look::Look;

use super::{FormPage, Mounting, TabbedForm, TabbedFormState};

struct Host {
    tabs: TabbedFormState,
    mounting: Mounting,
    name: TextEdit,
    look: Look,
    heard: Vec<usize>,
    error_from_poll: bool,
}

fn form(h: &Host) -> TabbedForm<Host> {
    TabbedForm::new("f", |h: &Host| &h.tabs, |h: &mut Host| &mut h.tabs)
        .mounting(h.mounting)
        .on_select(|h: &mut Host, i, _| h.heard.push(i))
}

fn pages(h: &Host) -> Vec<FormPage> {
    vec![
        FormPage::new("general", "General").errors(h.name.text.is_empty()),
        FormPage::new("script", "Script"),
        FormPage::new("behavior", "Behavior"),
    ]
}

fn body(h: &Host, i: usize) -> El {
    match i {
        0 => col().child(
            text_input(&h.name, h.look.kit.ty.ui)
                .single_line()
                .key("name")
                .label("Name")
                .size(200.0, 24.0)
                .on_edit(|h: &mut Host| &mut h.name),
        ),
        1 => {
            col()
                .key("script-scroll")
                .h(100.0)
                .scroll(ScrollSpec {
                    stick_bottom: false,
                })
                .child(col().key("script-lines").children(
                    (0..40).map(|r| el().h(20.0).w_full().child(text(format!("line {r}")))),
                ))
        }
        _ => col().child(
            el().key("behavior-button")
                .label("Behavior")
                .size(40.0, 20.0)
                .focusable(true)
                .on_press(|_: &mut Host| {}),
        ),
    }
}

fn view(h: &Host, _: &mut Cx<Host>) -> El {
    let save = el()
        .key("save")
        .label("Save")
        .size(60.0, 20.0)
        .focusable(true)
        .on_press_tx(|h: &mut Host, tx: &mut Tx| {
            if h.name.text.is_empty() {
                h.tabs.show_error(0, "name", tx);
            }
        });
    col()
        .key("dialog")
        .child(form(h).build(h, &h.look, &pages(h), body))
        .child(row().key("footer").child(save))
}

fn mount(mounting: Mounting, name: &str) -> Runtime<Host> {
    let host = Host {
        tabs: TabbedFormState::new(),
        mounting,
        name: TextEdit::new(name),
        look: Look::fallback(false),
        heard: Vec::new(),
        error_from_poll: false,
    };
    let mut rt = Runtime::new(host, view, (500.0, 400.0), Env::new(false, 1.0));
    rt.poll = Some(|h, _, tx| {
        let asked = std::mem::take(&mut h.error_from_poll);
        if asked {
            h.tabs.show_error(0, "name", tx);
        }
        h.tabs.tick(tx) || asked
    });
    rt.on_key = Some(|h, ev, tx| form(h).window_key(h, pages(h).len(), ev, tx));
    rt.frame(0.0);
    run(&mut rt, 3);
    rt
}

fn run(rt: &mut Runtime<Host>, n: usize) {
    for _ in 0..n {
        rt.frame(1.0 / 60.0);
    }
}

fn info(rt: &Runtime<Host>, key: &str) -> Option<ElementInfo> {
    rt.elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some(key))
}

fn focused(rt: &Runtime<Host>) -> Option<String> {
    rt.elements()
        .into_iter()
        .find(|e| e.focused)
        .and_then(|e| e.key)
}

fn tap(rt: &mut Runtime<Host>, key: &str) {
    let r = info(rt, key).expect(key).rect;
    rt.pointer_down(r[0] + r[2] / 2.0, r[1] + r[3] / 2.0);
    rt.pointer_up(r[0] + r[2] / 2.0, r[1] + r[3] / 2.0);
    run(rt, 3);
}

fn press(rt: &mut Runtime<Host>, key: Key, mods: Mods) {
    rt.key(KeyEvent { key, mods });
    run(rt, 3);
}

#[test]
fn tabbed_form_navigation_isolation_scroll_retention_and_error_focus() {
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

    // 1. Hidden kept pages stay out of a11y tree and Tab cycle; Ctrl+PageUp/Down ignores extra mods.
    let mut rt = mount(Mounting::Kept, "x");
    assert!(info(&rt, "behavior-button").is_some());
    let tree = rt.accessibility_json().to_string();
    assert!(!tree.contains("behavior-button") && !tree.contains("script-scroll"));
    tap(&mut rt, "f-tab-0");
    let seen: Vec<_> = (0..4)
        .map(|_| {
            press(&mut rt, Key::Tab, none);
            focused(&rt)
        })
        .collect();
    assert!(seen.iter().flatten().any(|k| k == "name"));
    assert!(!seen.iter().flatten().any(|k| k == "behavior-button"));

    for mods in [
        none,
        Mods {
            shift: true,
            ..ctrl
        },
        Mods { alt: true, ..ctrl },
    ] {
        press(&mut rt, Key::PageDown, mods);
    }
    assert_eq!(rt.state.tabs.selected(), 0);

    // 2. Arrows/Home/End/Tab, Ctrl+PageUp/Down focus transfer, scroll retention, and error focus across both modes.
    for mounting in [Mounting::Kept, Mounting::Rebuilt] {
        let mut rt = mount(mounting, "x");
        tap(&mut rt, "f-tab-0");
        for (k, want) in [
            (Key::Right, 1),
            (Key::Right, 2),
            (Key::Right, 0),
            (Key::Left, 2),
            (Key::Home, 0),
            (Key::End, 2),
            (Key::Home, 0),
        ] {
            press(&mut rt, k, none);
            assert_eq!(rt.state.tabs.selected(), want);
            assert_eq!(
                focused(&rt).as_deref(),
                Some(format!("f-tab-{want}").as_str())
            );
        }
        press(&mut rt, Key::Tab, none);
        assert_eq!(focused(&rt).as_deref(), Some("name"));
        press(&mut rt, Key::Tab, shift);
        assert_eq!(focused(&rt).as_deref(), Some("f-tab-0"));

        // Ctrl+PageUp/Down transfers body focus and leaves footer focus untouched.
        tap(&mut rt, "name");
        for (k, page, foc) in [
            (Key::PageUp, 2, "behavior-button"),
            (Key::PageDown, 0, "name"),
            (Key::PageDown, 1, "f-tab-1"),
            (Key::PageUp, 0, "f-tab-0"),
        ] {
            press(&mut rt, k, ctrl);
            assert_eq!(rt.state.tabs.selected(), page);
            assert_eq!(focused(&rt).as_deref(), Some(foc));
        }
        tap(&mut rt, "save");
        press(&mut rt, Key::PageDown, ctrl);
        assert_eq!(rt.state.tabs.selected(), 1);
        assert_eq!(focused(&rt).as_deref(), Some("save"));

        // Scroll retention for Kept vs reset for Rebuilt.
        let r = info(&rt, "script-scroll").unwrap().rect;
        rt.pointer_move(r[0] + 10.0, r[1] + 10.0);
        rt.wheel(r[0] + 10.0, r[1] + 10.0, -200.0);
        run(&mut rt, 60);
        let scrolled = info(&rt, "script-lines").map_or(0.0, |e| e.scrolled[1]);
        assert!(scrolled > 0.0);
        tap(&mut rt, "f-tab-2");
        run(&mut rt, 30);
        tap(&mut rt, "f-tab-1");
        let back = info(&rt, "script-lines").map_or(0.0, |e| e.scrolled[1]);
        assert_eq!(
            back,
            if matches!(mounting, Mounting::Kept) {
                scrolled
            } else {
                0.0
            }
        );

        // Failed save switches to General and focuses `name`.
        let mut ert = mount(mounting, "");
        tap(&mut ert, "f-tab-2");
        tap(&mut ert, "save");
        assert_eq!(ert.state.tabs.selected(), 0);
        assert_eq!(focused(&ert).as_deref(), Some("name"));
    }

    // Poll-triggered show_error focuses `name` too.
    let mut rt = mount(Mounting::Kept, "");
    tap(&mut rt, "f-tab-2");
    press(&mut rt, Key::Tab, none);
    assert_eq!(focused(&rt).as_deref(), Some("behavior-button"));
    rt.state.error_from_poll = true;
    run(&mut rt, 4);
    assert_eq!(focused(&rt).as_deref(), Some("name"));
}

// SPDX-License-Identifier: MIT

use std::cell::Cell;
use std::rc::Rc;

use rune::{Cx, El, Env, Key, KeyEvent, Mods, PhysicalInput, Runtime, clipboard, col, el};
use strata_kit::look::Look;

use super::super::*;

const DT: f64 = 1.0 / 60.0;

struct Host {
    code: CodeState,
    look: Look,
    views: Rc<Cell<usize>>,
    outside: bool,
}

fn runtime(text: String, poll: bool, outside: bool) -> (Runtime<Host>, Rc<Cell<usize>>) {
    let views = Rc::new(Cell::new(0));
    let mut rt = Runtime::new(
        Host {
            code: CodeState::new(text),
            look: Look::fallback(false),
            views: views.clone(),
            outside,
        },
        |h: &Host, cx: &mut Cx<Host>| -> El {
            h.views.set(h.views.get() + 1);
            let code =
                CodeView::new(|h: &Host| &h.code, |h: &mut Host| &mut h.code).build(h, &h.look, cx);
            if !h.outside {
                return code;
            }
            col()
                .w_full()
                .h_full()
                .child(
                    el().key("outside")
                        .w_full()
                        .h(30.0)
                        .focusable(true)
                        .on_press(|_: &mut Host| {}),
                )
                .child(col().w_full().grow(1.0).min_h(0.0).child(code))
        },
        (480.0, 240.0),
        Env::new(false, 1.0),
    );
    if poll {
        rt.poll = Some(|h, _, tx| h.code.poll(tx));
    }
    rt.frame(0.0);
    settle(&mut rt, 16);
    (rt, views)
}

fn settle(rt: &mut Runtime<Host>, max: usize) {
    for _ in 0..max {
        if !rt.frame(DT) && rt.next_wake() != Some(std::time::Duration::ZERO) {
            break;
        }
    }
}
fn send(rt: &mut Runtime<Host>, key: Key, mods: Mods) {
    rt.key(KeyEvent { key, mods });
    settle(rt, 8);
}
fn click(rt: &mut Runtime<Host>, x: f32, y: f32) {
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    settle(rt, 4);
}
fn row_rect(rt: &Runtime<Host>, row: usize) -> [f32; 4] {
    let needle = format!("/code-l{row}/");
    rt.elements()
        .into_iter()
        .find(|e| e.path.contains(&needle) && e.path.ends_with("/t"))
        .unwrap()
        .rect
}

#[test]
fn offscreen_drag_ctrl_a_mouse_to_keyboard_external_clear_and_deferred_a11y_poll() {
    let cmd = Mods {
        cmd: true,
        ..Mods::default()
    };
    let shift = Mods {
        shift: true,
        ..Mods::default()
    };
    let ctrl = Mods {
        ctrl: true,
        ..Mods::default()
    };

    let text: String = (0..12_000)
        .map(|i| format!("line {i:05} alpha beta\n"))
        .collect();
    let (mut rt, views) = runtime(text.clone(), false, false);
    let clip = clipboard::memory();
    rt.use_clipboard(&clip);

    // Off-screen drag commits zero views; Ctrl+A copies all 12k; Shift-click narrows; mouse -> Shift+Right extends.
    let r0 = row_rect(&rt, 0);
    rt.pointer_move(r0[0] + 0.5, r0[1] + 4.0);
    rt.pointer_down(r0[0] + 0.5, r0[1] + 4.0);
    rt.frame(DT);
    for _ in 0..10 {
        rt.wheel(200.0, 120.0, -120.0);
        rt.frame(DT);
    }
    views.set(0);
    for step in 0..6 {
        rt.pointer_move(r0[0] + 40.0 + step as f32 * 8.0, 120.0 + step as f32 * 8.0);
        rt.frame(DT);
    }
    assert_eq!(views.get(), 0);
    rt.pointer_up(r0[0] + 80.0, 160.0);
    rt.frame(DT);
    send(&mut rt, Key::Command('c'), cmd);
    let dragged = clip.text().unwrap().to_string();
    assert!(dragged.starts_with("line 00000") && dragged.lines().count() > 20);

    send(&mut rt, Key::Command('a'), cmd);
    send(&mut rt, Key::Command('c'), cmd);
    assert_eq!(clip.text().unwrap().len(), text.len());
    let rv = row_rect(&rt, rt.state.code.visible.start + 1);
    rt.physical_input(PhysicalInput::Modifiers(shift));
    click(&mut rt, rv[0] + 30.0, rv[1] + 4.0);
    rt.physical_input(PhysicalInput::Modifiers(Mods::default()));
    send(&mut rt, Key::Command('c'), cmd);
    assert!(clip.text().unwrap().len() < text.len());

    rt.pointer_move(rv[0] + 1.0, rv[1] + 4.0);
    rt.pointer_down(rv[0] + 1.0, rv[1] + 4.0);
    rt.pointer_move(rv[0] + 28.0, rv[1] + 4.0);
    rt.pointer_up(rv[0] + 28.0, rv[1] + 4.0);
    rt.frame(DT);
    let before = rt.selected_text().unwrap();
    send(&mut rt, Key::Right, shift);
    let ext = rt.state.code.copy_keyboard().unwrap();
    assert!(ext.len() > before.len() && ext.starts_with(&before));

    // External click invalidates stale keyboard and select-all state.
    let (mut rt, _) = runtime("alpha\nbeta\ngamma\n".into(), false, true);
    rt.update(|_, tx| tx.focus("code", true));
    rt.frame(DT);
    send(&mut rt, Key::Command('a'), cmd);
    assert!(rt.state.code.all_selected());
    click(&mut rt, 20.0, 15.0);
    rt.update(|_, tx| tx.focus("code", true));
    rt.frame(DT);
    send(&mut rt, Key::Left, shift);
    assert!(!rt.state.code.all_selected() && rt.state.code.copy_keyboard().is_none());

    // Poll defers a11y value during continuous scroll and updates once settled & on Ctrl+End/Home.
    let (mut rt, views) = runtime(
        (0..600).map(|i| format!("line {i}\n")).collect(),
        true,
        false,
    );
    let bar_val = |rt: &Runtime<Host>| {
        rt.accessibility_json()
            .to_string()
            .split("\"code-position\"")
            .nth(1)
            .and_then(|s| s.split("\"value\":\"").nth(1))
            .and_then(|s| s.split('"').next())
            .unwrap_or_default()
            .to_owned()
    };
    assert_eq!(bar_val(&rt), "Line 1 of 600");
    views.set(0);
    for _ in 0..8 {
        rt.wheel(200.0, 120.0, -120.0);
        rt.frame(DT);
    }
    assert_eq!(views.get(), 0);
    rt.frame(0.2);
    rt.frame(DT);
    let settled = bar_val(&rt);
    assert!(views.get() == 1 && settled.starts_with("Line ") && settled != "Line 1 of 600");
    rt.update(|_, tx| tx.focus("code", true));
    rt.frame(DT);
    send(&mut rt, Key::End, ctrl);
    assert_ne!(bar_val(&rt), settled);
    send(&mut rt, Key::Home, ctrl);
    assert_eq!(bar_val(&rt), "Line 1 of 600");
}

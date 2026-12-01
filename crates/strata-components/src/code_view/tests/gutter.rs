// SPDX-License-Identifier: MIT

use std::cell::Cell;
use std::rc::Rc;

use rune::{Cx, El, Env, Key, KeyEvent, Mods, PhysicalInput, Runtime, clipboard, col, el};
use strata_kit::look::Look;

use super::super::*;

struct Host {
    code: CodeState,
    look: Look,
    views: Rc<Cell<usize>>,
    poll_changes: Rc<Cell<usize>>,
    outside: bool,
    mounted: bool,
    modal_open: bool,
}

fn runtime(
    text: impl Into<String>,
    wrap: bool,
    size: (f32, f32),
    poll: bool,
    outside: bool,
) -> (Runtime<Host>, Rc<Cell<usize>>) {
    let views = Rc::new(Cell::new(0));
    let mut code = CodeState::new(text.into());
    code.set_wrap(wrap);
    let mut rt = Runtime::new(
        Host {
            code,
            look: Look::fallback(false),
            views: views.clone(),
            poll_changes: Rc::new(Cell::new(0)),
            outside,
            mounted: true,
            modal_open: false,
        },
        |h: &Host, cx: &mut Cx<Host>| -> El {
            h.views.set(h.views.get() + 1);
            let mut root = col().w_full().h_full();
            if h.outside {
                root = root.child(
                    el().key("outside")
                        .w_full()
                        .h(30.0)
                        .focusable(true)
                        .on_press(|_: &mut Host| {}),
                );
            }
            if h.mounted {
                let cv = CodeView::new(|s: &Host| &s.code, |s: &mut Host| &mut s.code)
                    .build(h, &h.look, cx);
                root = if h.outside {
                    root.child(col().w_full().grow(1.0).min_h(0.0).child(cv))
                } else {
                    root.child(cv)
                };
            }
            if h.modal_open {
                root = root.child(
                    el().key("modal")
                        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
                        .focusable(true)
                        .modal(true, |s: &mut Host| s.modal_open = false),
                );
            }
            root
        },
        size,
        Env::new(false, 1.0),
    );
    if poll {
        rt.poll = Some(|h, _, tx| {
            let changed = h.code.poll(tx);
            if changed {
                h.poll_changes.set(h.poll_changes.get() + 1);
            }
            changed
        });
    }
    rt.frame(0.0);
    for _ in 0..16 {
        if !rt.frame(1.0 / 60.0) {
            break;
        }
    }
    (rt, views)
}

fn frames(rt: &mut Runtime<Host>, n: usize) {
    for _ in 0..n {
        rt.frame(1.0 / 60.0);
    }
}
fn cell(rt: &Runtime<Host>, row: usize, suffix: &str) -> [f32; 4] {
    let needle = format!("/code-l{row}/");
    rt.elements()
        .into_iter()
        .find(|e| e.path.contains(&needle) && e.path.ends_with(suffix))
        .unwrap()
        .rect
}
fn row_y(rt: &Runtime<Host>, row: usize) -> f32 {
    let r = cell(rt, row, "/n");
    r[1] + r[3] * 0.5
}
fn gutter_x(rt: &Runtime<Host>) -> f32 {
    let r = cell(rt, rt.state.code.visible.start, "/n");
    r[0] + r[2] * 0.4
}
fn click(rt: &mut Runtime<Host>, x: f32, y: f32) {
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(1.0 / 60.0);
}
fn click_row(rt: &mut Runtime<Host>, gx: f32, row: usize) {
    let y = row_y(rt, row);
    click(rt, gx, y);
}
fn press_at(rt: &mut Runtime<Host>, x: f32, y: f32) {
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.frame(1.0 / 60.0);
}
fn copy(rt: &mut Runtime<Host>, clip: &clipboard::MemoryClipboard) -> Option<String> {
    rt.key(KeyEvent {
        key: Key::Command('c'),
        mods: Mods {
            cmd: true,
            ..Mods::default()
        },
    });
    for _ in 0..6 {
        if !rt.frame(1.0 / 60.0) {
            break;
        }
    }
    clip.text().map(|t| t.to_string())
}
fn shift(rt: &mut Runtime<Host>, on: bool) {
    rt.physical_input(PhysicalInput::Modifiers(Mods {
        shift: on,
        ..Mods::default()
    }));
}
fn assert_idle(rt: &mut Runtime<Host>, label: &str) {
    frames(rt, 4);
    let stopped = rt.state.code.scroll_offset();
    for _ in 0..5 {
        rt.frame(0.2);
    }
    rt.frame(1.0 / 60.0);
    assert!(
        rt.state.code.scroll_offset() == stopped
            && rt.wake_deadline().is_none()
            && !rt.frame(1.0 / 60.0),
        "{label}"
    );
}

#[test]
fn gutter_click_sentinel_continuation_shift_extend_and_zero_view_drag() {
    let long_line = "abcd".repeat(1250);
    let (mut rt, _) = runtime(
        format!("alpha\n\n{long_line}\nomega\n"),
        false,
        (480.0, 240.0),
        false,
        false,
    );
    let clip = clipboard::memory();
    rt.use_clipboard(&clip);
    let gx = gutter_x(&rt);

    // Normal line uses transparent sentinel; empty line copies "\n"; continuation row selects full chunked line.
    click_row(&mut rt, gx, 0);
    assert!(
        matches!(rt.text_selection(), Some((p, r)) if p.ends_with("/code-gutter-sel") && r == (0..1))
            && copy(&mut rt, &clip).as_deref() == Some("alpha\n")
    );
    click_row(&mut rt, gx, 1);
    assert_eq!(copy(&mut rt, &clip).as_deref(), Some("\n"));
    assert!(rt.state.code.rows().row(3).cont && rt.state.code.rows().row(3).line == 2);
    click_row(&mut rt, gx, 3);
    assert_eq!(copy(&mut rt, &clip), Some(format!("{long_line}\n")));

    // Shift+click extends from gutter anchor, flips above anchor, and extends from text drag.
    let (mut rt, _) = runtime(
        "zero\none\ntwo\nthree\nfour\nfive\n",
        false,
        (360.0, 240.0),
        false,
        false,
    );
    let gx = gutter_x(&rt);
    click_row(&mut rt, gx, 2);
    shift(&mut rt, true);
    click_row(&mut rt, gx, 4);
    assert_eq!(
        rt.state.code.copy_keyboard().as_deref(),
        Some("two\nthree\nfour\n")
    );
    click_row(&mut rt, gx, 0);
    shift(&mut rt, false);
    assert_eq!(
        rt.state.code.copy_keyboard().as_deref(),
        Some("zero\none\ntwo\n")
    );

    let r1 = cell(&rt, 1, "/t");
    press_at(&mut rt, r1[0] + 1.0, r1[1] + 4.0);
    rt.pointer_move(r1[0] + 20.0, r1[1] + 4.0);
    rt.pointer_up(r1[0] + 20.0, r1[1] + 4.0);
    rt.frame(1.0 / 60.0);
    shift(&mut rt, true);
    click_row(&mut rt, gx, 3);
    shift(&mut rt, false);
    assert!(
        rt.state.code.gutter_highlighted_lines() == Some((1, 3))
            && rt.state.code.copy_keyboard().as_deref() == Some("one\ntwo\nthree\n")
    );

    // Vertical drag down/up across wrapped & unwrapped rows commits zero views.
    let wrapped = "the quick brown fox jumps over the lazy dog repeatedly to wrap across several visual lines";
    let text = format!("line 0\n{wrapped}\nline 2\nline 3\nline 4\nline 5\n");
    for wrap in [false, true] {
        let (mut rt, views) = runtime(text.clone(), wrap, (260.0, 240.0), false, false);
        rt.use_clipboard(&clip);
        rt.update(|_, tx| tx.focus("code", false));
        rt.frame(1.0 / 60.0);
        rt.check_live_only(false);
        let (gx, y0, y2, y4) = (gutter_x(&rt), row_y(&rt, 0), row_y(&rt, 2), row_y(&rt, 4));
        views.set(0);
        press_at(&mut rt, gx, y2);
        rt.pointer_move(180.0, y4);
        rt.frame(1.0 / 60.0);
        assert_eq!(rt.state.code.gutter_highlighted_lines(), Some((2, 4)));
        rt.pointer_move(gx, y0);
        rt.frame(1.0 / 60.0);
        rt.pointer_up(gx, y0);
        rt.frame(1.0 / 60.0);
        assert!(
            views.get() == 0
                && rt.state.code.gutter_highlighted_lines() == Some((0, 2))
                && copy(&mut rt, &clip) == Some(format!("line 0\n{wrapped}\nline 2\n"))
        );
    }
}

#[test]
fn gutter_autoscroll_external_click_and_interrupts_rest_idle() {
    let long_doc: String = (0..200).map(|i| format!("line {i:03}\n")).collect();
    let (mut rt, _) = runtime(long_doc.clone(), true, (400.0, 200.0), true, false);
    let clip = clipboard::memory();
    rt.use_clipboard(&clip);
    rt.update(|_, tx| tx.focus("code", false));
    rt.frame(1.0 / 60.0);
    rt.check_live_only(false);

    let (gx, init_end) = (gutter_x(&rt), rt.state.code.visible.end);
    rt.state.poll_changes.set(0);
    let y1 = row_y(&rt, 1);
    press_at(&mut rt, gx, y1);
    rt.pointer_move(gx, 280.0);
    frames(&mut rt, 40);
    let (lo, hi) = rt.state.code.gutter_highlighted_lines().unwrap();
    assert!(
        rt.state.poll_changes.get() == 0
            && rt.state.code.scroll_offset() > 100.0
            && lo == 1
            && hi > init_end + 5
    );
    rt.pointer_up(gx, 280.0);
    assert_idle(&mut rt, "downward release");
    let (_, final_hi) = rt.state.code.gutter_highlighted_lines().unwrap();
    let copied = copy(&mut rt, &clip).unwrap();
    assert!(copied.starts_with("line 001\n") && copied.ends_with(&format!("line {final_hi:03}\n")));

    // Upward auto-scroll halts when pointer returns inside viewport and rests idle on release.
    let start_row = rt.state.code.visible.start + 2;
    let (y_start, before_up) = (row_y(&rt, start_row), rt.state.code.scroll_offset());
    press_at(&mut rt, gx, y_start);
    rt.pointer_move(gx, -80.0);
    frames(&mut rt, 15);
    let after_up = rt.state.code.scroll_offset();
    assert!(after_up < before_up - 80.0 && after_up > 80.0);
    rt.pointer_move(gx, 100.0);
    rt.frame(1.0 / 60.0);
    let mid = rt.state.code.scroll_offset();
    frames(&mut rt, 10);
    assert_eq!(rt.state.code.scroll_offset(), mid);
    rt.pointer_up(gx, 100.0);
    assert_idle(&mut rt, "upward release");

    // External click clears gutter highlight (multi-line & empty line); unmount/modal/hide-gutter stop wakes.
    let (mut rt, _) = runtime("alpha\n\nbeta\ngamma\n", false, (400.0, 240.0), true, true);
    let gx = gutter_x(&rt);
    click_row(&mut rt, gx, 1);
    assert_eq!(rt.state.code.gutter_highlighted_lines(), Some((1, 1)));
    click(&mut rt, 20.0, 15.0);
    frames(&mut rt, 3);
    assert_eq!(
        (
            rt.state.code.gutter_highlighted_lines(),
            rt.state.code.keyboard_selection()
        ),
        (None, None)
    );

    type Interrupt = (&'static str, fn(&mut Host, &mut rune::Tx));
    let interrupts: [Interrupt; 3] = [
        ("suspended", |s, _| s.mounted = false),
        ("modal", |s, tx| {
            s.modal_open = true;
            tx.focus("modal", true);
        }),
        ("no line numbers", |s, _| s.code.set_line_numbers(false)),
    ];
    for (label, act) in interrupts {
        let (mut rt, _) = runtime(long_doc.clone(), false, (400.0, 200.0), true, false);
        let (gx, y1) = (gutter_x(&rt), row_y(&rt, 1));
        press_at(&mut rt, gx, y1);
        rt.pointer_move(gx, 280.0);
        frames(&mut rt, 8);
        assert!(rt.state.code.scroll_offset() > 20.0 && rt.wake_deadline().is_some());
        rt.update(act);
        assert_idle(&mut rt, label);
    }
}

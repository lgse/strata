// SPDX-License-Identifier: MIT

use std::rc::Rc;
use std::time::Instant;

use rune::{Cx, El, Env, Key, KeyEvent, Mods, Runtime, col};
use strata_kit::look::Look;

use super::super::{DEFAULT_VERSION, IconPicker, IconPickerState, Page, PickerSource};

const FRAME: f64 = 1.0 / 120.0;
const BUDGET: f64 = 1000.0 / 60.0;

struct Host {
    st: IconPickerState,
    look: Look,
}

fn view(h: &Host, _: &mut Cx<Host>) -> El {
    let p = IconPicker::new(
        "p",
        |h: &Host| &h.st,
        |h: &mut Host| &mut h.st,
        |h: &Host| &h.look,
    );
    col().child(p.build(h, &h.look))
}

fn p95(v: &mut [f64]) -> f64 {
    v.sort_by(f64::total_cmp);
    v[((v.len() - 1) as f64 * 0.95).round() as usize]
}

fn key(rt: &mut Runtime<Host>, key: Key, mods: Mods) -> f64 {
    let t = Instant::now();
    rt.key(KeyEvent { key, mods });
    rt.frame(FRAME);
    t.elapsed().as_secs_f64() * 1e3
}

#[test]
#[ignore = "perf: run with --profile perf -- --ignored --nocapture"]
fn typing_switching_and_paging_stay_within_a_frame() {
    let source = PickerSource::catalog(&strata_kit::icons::lucide::SET)
        .chain(PickerSource::emoji(DEFAULT_VERSION));
    let items = source.items().len();
    let mut rt = Runtime::new(
        Host {
            st: IconPickerState::new(Rc::new(source)),
            look: Look::fallback(false),
        },
        view,
        (900.0, 700.0),
        Env::new(false, 2.0),
    );
    rt.frame(0.0);
    let f = rt
        .elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some("p-field"))
        .unwrap()
        .rect;
    let (x, y) = (f[0] + 20.0, f[1] + f[3] / 2.0);
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.frame(FRAME);
    rt.pointer_up(x, y);
    rt.frame(FRAME);

    let (plain, ctrl) = (
        Mods::default(),
        Mods {
            ctrl: true,
            ..Mods::default()
        },
    );
    let mut typing = Vec::new();
    for _ in 0..5 {
        for c in ["s", "m", "i", "l", "i", "n", "g", " ", "f", "a", "c", "e"] {
            typing.push(key(&mut rt, Key::Text(c.into()), plain));
        }
        for _ in 0..12 {
            typing.push(key(&mut rt, Key::Backspace, plain));
        }
    }
    assert_eq!(rt.state.st.query(), "");

    let tabs = rt.state.st.tabs().len();
    let mut switching: Vec<_> = (0..2 * tabs)
        .map(|_| key(&mut rt, Key::Text("n".into()), ctrl))
        .collect();
    let people = rt
        .state
        .st
        .tabs()
        .into_iter()
        .position(|p| matches!(p, Page::Category(3)))
        .unwrap();
    for _ in 0..people {
        key(&mut rt, Key::Text("n".into()), ctrl);
    }
    key(&mut rt, Key::Tab, plain);
    let mut paging: Vec<_> = (0..30)
        .map(|_| key(&mut rt, Key::PageDown, plain))
        .collect();

    let (type95, switch95, page95) = (p95(&mut typing), p95(&mut switching), p95(&mut paging));
    eprintln!(
        "C20d perf ({items}): keystroke p95 {type95:.2} ms, switch p95 {switch95:.2} ms, page p95 {page95:.2} ms"
    );
    assert!(type95 <= 4.0 && switch95 <= BUDGET && page95 <= BUDGET);
}

// SPDX-License-Identifier: MIT

use rune::{Cx, El, Env, Key, KeyEvent, Mods, Runtime, Tx, col, el};
use strata_kit::look::Look;

use super::{attach_modal_key_preview, with_modal_key_preview};
use crate::dialog::DialogShell;

struct Host {
    open: bool,
    preview_hits: usize,
}

fn preview(host: &mut Host, ev: &KeyEvent, tx: &mut Tx) -> bool {
    if ev.mods.ctrl && ev.key == Key::Command('[') {
        host.preview_hits += 1;
        tx.send_key(KeyEvent {
            key: Key::Escape,
            mods: Mods::default(),
        });
        return true;
    }
    false
}

fn view(host: &Host, _: &mut Cx<Host>) -> El {
    let look = Look::fallback(true);
    let mut layer = Vec::new();
    with_modal_key_preview(preview, || {
        DialogShell::new("sample", "Sample", |host: &mut Host| host.open = false)
            .open(host.open)
            .reduced_motion(true)
            .child(el().key("inside").size(80.0, 30.0).focusable(true))
            .build(&look, &mut layer);
    });
    let base = col()
        .size(400.0, 300.0)
        .child(el().key("behind").size(80.0, 30.0).focusable(true));
    rune_kit::root(base, layer).on_key_preview(preview)
}

#[test]
fn modal_dialog_receives_host_key_preview_and_replays_escape() {
    let mut rt = Runtime::new(
        Host {
            open: true,
            preview_hits: 0,
        },
        view,
        (400.0, 300.0),
        Env::new(true, 1.0),
    );
    rt.frame(0.0);
    assert!(rt.state.open);

    rt.key(KeyEvent {
        key: Key::Command('['),
        mods: Mods {
            ctrl: true,
            ..Mods::default()
        },
    });
    // Without a poll hook, `Tx::send_key` queues the synthetic key for the next frame.
    rt.frame(0.0);
    rt.frame(0.0);

    assert_eq!(rt.state.preview_hits, 1);
    assert!(!rt.state.open, "replayed Escape should dismiss the modal");
}

#[test]
fn attach_modal_key_preview_is_noop_outside_scope() {
    // After a scope finishes (including after panic unwind), no hook remains registered.
    let result = std::panic::catch_unwind(|| {
        with_modal_key_preview::<Host, ()>(preview, || panic!("unwind"));
    });
    assert!(result.is_err());

    let mut rt = Runtime::new(
        Host {
            open: true,
            preview_hits: 0,
        },
        |_host, _| {
            let modal = attach_modal_key_preview(
                col()
                    .key("direct")
                    .size(200.0, 120.0)
                    .child(el().key("btn").size(80.0, 30.0).focusable(true))
                    .modal(true, |host: &mut Host| host.open = false),
            );
            col().size(300.0, 200.0).child(modal)
        },
        (300.0, 200.0),
        Env::new(true, 1.0),
    );
    rt.frame(0.0);
    rt.key(KeyEvent {
        key: Key::Command('['),
        mods: Mods {
            ctrl: true,
            ..Mods::default()
        },
    });
    rt.frame(0.0);
    assert_eq!(rt.state.preview_hits, 0);
    assert!(rt.state.open);
}

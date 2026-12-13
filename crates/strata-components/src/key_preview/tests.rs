// SPDX-License-Identifier: MIT

use rune::{Cx, El, Env, Key, KeyEvent, Mods, Runtime, Tx, col, el};
use strata_kit::look::Look;

use super::{attach_modal_key_preview, with_modal_key_preview};
use crate::{
    dialog::{DialogShell, dropdown::Dropdown},
    location_bar::{Crumb, LocationBar, LocationBarState, Trail},
};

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

fn ctrl_bracket() -> KeyEvent {
    KeyEvent {
        key: Key::Command('['),
        mods: Mods {
            ctrl: true,
            ..Mods::default()
        },
    }
}

#[test]
fn modal_key_preview_replays_escape_and_clears_after_scope_or_unwind() {
    fn view(host: &Host, _: &mut Cx<Host>) -> El {
        let look = Look::fallback(true);
        let mut layer = Vec::new();
        with_modal_key_preview(preview, || {
            DialogShell::new("sample", "Sample", |h: &mut Host| h.open = false)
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
    rt.key(ctrl_bracket());
    rt.frame(0.0);
    rt.frame(0.0);
    assert!(!rt.state.open && rt.state.preview_hits == 1);

    assert!(
        std::panic::catch_unwind(|| with_modal_key_preview::<Host, ()>(preview, || panic!(
            "unwind"
        )))
        .is_err()
    );
    let mut rt = Runtime::new(
        Host {
            open: true,
            preview_hits: 0,
        },
        |_, _| {
            let modal = attach_modal_key_preview(
                col()
                    .key("direct")
                    .size(200.0, 120.0)
                    .child(el().key("btn").size(80.0, 30.0).focusable(true))
                    .modal(true, |h: &mut Host| h.open = false),
            );
            col().size(300.0, 200.0).child(modal)
        },
        (300.0, 200.0),
        Env::new(true, 1.0),
    );
    rt.frame(0.0);
    rt.key(ctrl_bracket());
    rt.frame(0.0);
    assert!(rt.state.open && rt.state.preview_hits == 0);
}

#[test]
fn dropdown_and_location_menu_attach_modal_key_preview() {
    struct PopupHost {
        dropdown_open: bool,
        location: LocationBarState,
        preview_hits: usize,
    }

    fn popup_preview(host: &mut PopupHost, ev: &KeyEvent, tx: &mut Tx) -> bool {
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

    fn view(host: &PopupHost, cx: &mut Cx<PopupHost>) -> El {
        let look = Look::fallback(true);
        let mut layer = Vec::new();
        let trail = Trail::new(
            vec![
                Crumb::new("/", "/").joins_next(true),
                Crumb::new("/tmp", "tmp"),
            ],
            "/tmp",
        );
        let (bar, dd) = with_modal_key_preview(popup_preview, || {
            let bar = LocationBar::new(
                "loc",
                &look,
                &trail,
                &host.location,
                |h: &mut PopupHost| &mut h.location,
                |_: &mut PopupHost, _, _| {},
            )
            .build(cx, &mut layer);
            let dd = Dropdown::new("fs", "Filesystem", vec!["ext4".into(), "exFAT".into()], 0)
                .open(host.dropdown_open)
                .on_close(|h: &mut PopupHost| h.dropdown_open = false)
                .build(&look, &mut layer);
            (bar, dd)
        });
        let base = col().size(400.0, 300.0).child(bar).child(dd);
        rune_kit::root(base, layer).on_key_preview(popup_preview)
    }

    // 1. Open dialog::Dropdown popup receives modal key preview and closes via Escape alias.
    let mut rt = Runtime::new(
        PopupHost {
            dropdown_open: true,
            location: LocationBarState::new(),
            preview_hits: 0,
        },
        view,
        (400.0, 300.0),
        Env::new(true, 1.0),
    );
    rt.frame(0.0);
    rt.key(ctrl_bracket());
    rt.frame(0.0);
    rt.frame(0.0);
    assert!(!rt.state.dropdown_open && rt.state.preview_hits == 1);

    // 2. Open location_bar ancestor menu receives modal key preview and closes via Escape alias.
    rt.update(|h, _| h.location.open_menu(40.0, 40.0));
    rt.frame(0.0);
    rt.key(ctrl_bracket());
    rt.frame(0.0);
    rt.frame(0.0);
    assert!(rt.state.location.menu().is_none() && rt.state.preview_hits == 2);
}

// SPDX-License-Identifier: MIT

use rune::{Env, Runtime, el};
use strata_kit::look::Look;

use super::*;

const R: DrawerRules = DrawerRules::STRATA;

/// Runs `f` on a drawer in a handler, as a host does.
fn in_handler(
    st: DrawerState,
    f: impl FnOnce(&mut DrawerState, &mut rune::Tx) + 'static,
) -> DrawerState {
    let mut rt = Runtime::new(
        st,
        |_: &DrawerState, _: &mut rune::Cx<DrawerState>| el(),
        (10.0, 10.0),
        Env::default(),
    );
    rt.frame(0.0);
    rt.update(f);
    rt.state.clone()
}

#[test]
fn closing_keeps_the_manual_width_and_ends_find() {
    let mut st = DrawerState::new();
    st.set_manual_width(&R, 480.0);
    let st = in_handler(st, |st, tx| {
        let look = Look::fallback(false);
        st.open(&look, tx);
        st.open_find();
        st.find.query.replace_text("needle");
        st.close(&look, tx);
    });
    assert!(!st.is_open());
    assert_eq!(
        st.manual_width(),
        Some(480.0),
        "reopening restores the width"
    );
    assert!(!st.is_finding());
    assert_eq!(st.find_query(), "", "closing the drawer clears the query");
}

#[test]
fn reopening_find_keeps_the_query_selected() {
    let mut st = DrawerState::new();
    st.open_find();
    st.find.query.replace_text("needle");
    st.find.open = false;
    st.open_find();
    assert!(st.find.query.focused);
    assert_eq!(st.find.query.selected(), "needle");
}

#[test]
fn a_closed_drawer_is_never_suspended_and_reopening_reconciles_with_the_host() {
    let mut st = DrawerState::new();
    st.open_at_once();
    st.suspended = true;
    assert!(st.is_suspended());
    let st = in_handler(st, |st, tx| st.close(&Look::fallback(false), tx));
    assert!(!st.is_suspended(), "nothing to pause while closed");
    // The host last heard Suspend(true); the next open's fit marker owes it Suspend(false).
    assert!(st.suspended);
}

#[test]
fn return_on_a_drawer_button_fires_its_intent() {
    use rune::{Key, KeyEvent};

    struct Host {
        drawer: DrawerState,
        closed: bool,
    }

    fn view(host: &Host, cx: &mut rune::Cx<Host>) -> El {
        let look = Look::fallback(false);
        PreviewDrawer::new(&host.drawer, |h: &mut Host| &mut h.drawer)
            .placeholder("Ready")
            .on_intent(|h, intent, _| {
                if intent == DrawerIntent::Closed {
                    h.closed = true;
                }
            })
            .build(el().key("files").focusable(true), &look, cx)
    }

    let mut drawer = DrawerState::new();
    drawer.open_at_once();
    let mut rt = Runtime::new(
        Host {
            drawer,
            closed: false,
        },
        view,
        (800.0, 400.0),
        Env::default(),
    );
    rt.frame(0.0);
    rt.settle_all();
    rt.frame(0.0);
    let open = rt
        .elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some("preview-open"))
        .expect("Open button stays visible on placeholder");
    assert!(!open.focusable, "Open button is disabled on placeholder");
    rt.update(|_, tx| tx.focus("preview-close", true));
    rt.frame(0.0);
    rt.key(KeyEvent {
        key: Key::Enter,
        mods: rune::Mods::default(),
    });
    // The sent Space lands on the next frame.
    rt.frame(1.0 / 60.0);
    rt.frame(1.0 / 60.0);
    assert!(
        rt.state.closed,
        "Return on Close fires DrawerIntent::Closed"
    );
}

struct FindHost {
    drawer: DrawerState,
    doc: crate::document_view::DocumentState,
    look: Look,
}

fn find_host_view(host: &FindHost, cx: &mut rune::Cx<FindHost>) -> El {
    let body = crate::document_view::DocumentView::new(|h: &FindHost| &h.doc, |h| &mut h.doc)
        .build(host, &host.look, cx);
    PreviewDrawer::new(&host.drawer, |h: &mut FindHost| &mut h.drawer)
        .hosted(&host.doc, |h: &mut FindHost| &mut h.doc)
        .content(body)
        .build(el().key("files").focusable(true), &host.look, cx)
}

fn find_host_poll(host: &mut FindHost, clock: f64, tx: &mut rune::Tx) -> bool {
    host.doc.tick(clock) | host.doc.flush(tx)
}

fn assert_find_close_keeps_selection(by_button: bool) {
    use std::sync::Arc;

    use rune::{Key, KeyEvent, Mods, clipboard};

    use crate::document_view::{Document, DocumentState, Unit, UnitKind};

    let mut drawer = DrawerState::new();
    drawer.open_at_once();
    let doc = DocumentState::new(Arc::new(Document::new(vec![
        Unit::new(UnitKind::Paragraph, "First needle here."),
        Unit::new(UnitKind::Paragraph, "Second NEEDLE here."),
    ])))
    .key("preview-document");
    let state = FindHost {
        drawer,
        doc,
        look: Look::fallback(false),
    };
    let mut rt = Runtime::new(state, find_host_view, (900.0, 500.0), Env::default());
    rt.poll = Some(find_host_poll);
    let clip = clipboard::memory();
    rt.use_clipboard(&clip);
    rt.frame(0.0);
    rt.settle_all();

    rt.update(|h, _| {
        h.drawer.start_find("needle");
        h.doc.find("needle");
        h.doc.find_step(true);
    });
    rt.frame(1.0 / 60.0);
    rt.settle_all();
    assert_eq!(rt.selected_text().as_deref(), Some("NEEDLE"));

    if by_button {
        let rect = rt
            .elements()
            .into_iter()
            .find(|e| e.path.ends_with("/preview-find-close"))
            .expect("close button")
            .rect;
        let (x, y) = (rect[0] + rect[2] / 2.0, rect[1] + rect[3] / 2.0);
        rt.pointer_move(x, y);
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
    } else {
        rt.key(KeyEvent {
            key: Key::Escape,
            mods: Mods::default(),
        });
    }
    rt.frame(1.0 / 60.0);
    rt.settle_all();
    assert_eq!(rt.selected_text().as_deref(), Some("NEEDLE"));

    let copy = KeyEvent {
        key: Key::Command('c'),
        mods: Mods {
            cmd: true,
            ctrl: true,
            ..Mods::default()
        },
    };
    rt.key(copy);
    rt.frame(1.0 / 60.0);
    assert_eq!(clip.text().as_deref().map(String::as_str), Some("NEEDLE"));
}

#[test]
fn closing_find_keeps_the_matched_selection_for_copy() {
    assert_find_close_keeps_selection(false);
    assert_find_close_keeps_selection(true);
}

#[test]
fn focus_content_when_shown_lands_when_the_viewer_mounts() {
    struct DeferredHost {
        drawer: DrawerState,
        loaded: bool,
        look: Look,
    }

    fn deferred_view(host: &DeferredHost, cx: &mut rune::Cx<DeferredHost>) -> El {
        let body = if host.loaded {
            el().key("preview-viewer").focusable(true).w_full().h_full()
        } else {
            el().key("preview-awaiting").w_full().h_full()
        };
        PreviewDrawer::new(&host.drawer, |h: &mut DeferredHost| &mut h.drawer)
            .content(body)
            .build(
                el().key("files").focusable(true).w_full().h_full(),
                &host.look,
                cx,
            )
    }

    let mut drawer = DrawerState::new();
    drawer.open_at_once();
    let mut rt = Runtime::new(
        DeferredHost {
            drawer,
            loaded: false,
            look: Look::fallback(false),
        },
        deferred_view,
        (900.0, 500.0),
        Env::default(),
    );
    rt.frame(0.0);
    rt.update(|h, tx| {
        tx.focus("files", true);
        let _ = h;
    });
    rt.frame(1.0 / 60.0);

    // Ask to focus the preview body while only the non-focusable placeholder is mounted.
    rt.update(|h, tx| h.drawer.focus_content_when_shown(tx));
    rt.frame(1.0 / 60.0);
    let focused = |rt: &mut Runtime<DeferredHost>| {
        rt.elements()
            .into_iter()
            .find(|e| e.focused && !e.exiting)
            .and_then(|e| e.key)
    };
    assert_eq!(focused(&mut rt).as_deref(), Some("files"));

    // Once the focusable viewer mounts, the owed focus lands on it automatically.
    rt.update(|h, _| h.loaded = true);
    rt.frame(1.0 / 60.0);
    assert_eq!(focused(&mut rt).as_deref(), Some("preview-viewer"));
}

#[test]
fn overlay_above_divider_takes_pointer_hits_while_divider_stays_draggable() {
    struct OverlayHost {
        drawer: DrawerState,
        look: Look,
        overlay_open: bool,
        overlay_hits: u32,
    }

    fn overlay_view(host: &OverlayHost, cx: &mut rune::Cx<OverlayHost>) -> El {
        let base = PreviewDrawer::new(&host.drawer, |h: &mut OverlayHost| &mut h.drawer)
            .placeholder("Ready")
            .build(
                el().key("files").focusable(true).w_full().h_full(),
                &host.look,
                cx,
            );
        let overlay = host.overlay_open.then(|| {
            el().key("menu-overlay")
                .role("button")
                .absolute(0.0, 0.0)
                .w(900.0)
                .h(500.0)
                .fill(host.look.kit.c.surface_raised)
                .on_press(|h: &mut OverlayHost| h.overlay_hits += 1)
        });
        rune_kit::root(base, overlay)
    }

    let mut drawer = DrawerState::new();
    drawer.open_at_once();
    let mut rt = Runtime::new(
        OverlayHost {
            drawer,
            look: Look::fallback(false),
            overlay_open: true,
            overlay_hits: 0,
        },
        overlay_view,
        (900.0, 500.0),
        Env::default(),
    );
    rt.frame(0.0);
    rt.settle_all();

    let grip = rt
        .elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some("preview-grip"))
        .expect("preview divider grip")
        .rect;
    let (x, y) = (grip[0] + grip[2] / 2.0, grip[1] + grip[3] / 2.0);

    // An overlay in rune_kit::root's layer must paint and hit-test above the divider.
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(1.0 / 60.0);
    assert_eq!(rt.state.overlay_hits, 1);
    assert_eq!(rt.state.drawer.manual_width(), None);

    // Once the overlay closes, dragging the divider at the same coordinates resizes the drawer.
    rt.update(|h, _| h.overlay_open = false);
    rt.frame(1.0 / 60.0);
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.pointer_move(x - 40.0, y);
    rt.pointer_up(x - 40.0, y);
    rt.frame(1.0 / 60.0);
    assert!(
        rt.state.drawer.manual_width().is_some(),
        "divider must still resize the drawer when no overlay covers it"
    );
}

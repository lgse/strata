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

struct FakeFindView {
    status: Option<FindStatus>,
    partial: bool,
    queries: Vec<String>,
    steps: Vec<bool>,
    ended: bool,
}

impl HostedPreview for FakeFindView {
    fn searchable(&self) -> bool {
        true
    }
    fn find(&mut self, query: &str) {
        self.queries.push(query.to_owned());
        if !query.is_empty() && self.status.is_none() {
            self.status = Some(FindStatus {
                current: Some(1),
                total: 94_466,
            });
        }
    }
    fn find_step(&mut self, forward: bool) {
        self.steps.push(forward);
    }
    fn find_end(&mut self) {
        self.ended = true;
    }
    fn find_status(&self) -> Option<FindStatus> {
        self.status
    }
    fn find_partial(&self) -> bool {
        self.partial
    }
}

struct LayoutHost {
    drawer: DrawerState,
    view: FakeFindView,
    look: Look,
}

fn layout_host_view(host: &LayoutHost, cx: &mut rune::Cx<LayoutHost>) -> El {
    let labels = DrawerLabels {
        match_of: |n, total| {
            if total == 94_466 {
                format!("Match {n} of 94,466")
            } else {
                format!("Match {n} of {total}")
            }
        },
        ..DrawerLabels::default()
    };
    PreviewDrawer::new(&host.drawer, |h: &mut LayoutHost| &mut h.drawer)
        .arrangement(Arrangement::List)
        .labels(labels)
        .hosted(&host.view, |h: &mut LayoutHost| &mut h.view)
        .content(el().key("preview-doc").w_full().h_full())
        .build(
            el().key("files").focusable(true).w_full().h_full(),
            &host.look,
            cx,
        )
}

fn find_element(rt: &Runtime<LayoutHost>, key: &str) -> rune::ElementInfo {
    rt.elements()
        .into_iter()
        .find(|e| !e.exiting && e.key.as_deref() == Some(key))
        .unwrap_or_else(|| panic!("missing element {key}"))
}

fn element_rect(rt: &Runtime<LayoutHost>, key: &str) -> [f32; 4] {
    find_element(rt, key).rect
}

fn input_element(rt: &Runtime<LayoutHost>) -> rune::ElementInfo {
    rt.elements()
        .into_iter()
        .find(|e| !e.exiting && e.path.ends_with("/preview-find-field/value/input"))
        .expect("missing find text-input#input")
}

fn click_center(rt: &mut Runtime<LayoutHost>, key: &str) {
    let rect = element_rect(rt, key);
    let (x, y) = (rect[0] + rect[2] / 2.0, rect[1] + rect[3] / 2.0);
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(1.0 / 60.0);
    rt.settle_all();
}

fn type_text(rt: &mut Runtime<LayoutHost>, text: &str) {
    for ch in text.chars() {
        rt.key(rune::KeyEvent {
            key: rune::Key::Text(ch.to_string()),
            mods: rune::Mods::default(),
        });
        rt.frame(1.0 / 60.0);
    }
    rt.settle_all();
}

fn assert_within_bar(bar: [f32; 4], child: [f32; 4], name: &str) {
    let tol = 0.5;
    assert!(
        child[2] > 0.0 && child[3] > 0.0,
        "{name} must have positive size, got {child:?}"
    );
    assert!(
        child[0] >= bar[0] - tol && child[0] + child[2] <= bar[0] + bar[2] + tol,
        "{name} ({child:?}) overflows preview-find-bar horizontally ({bar:?})"
    );
    assert!(
        child[1] >= bar[1] - tol && child[1] + child[3] <= bar[1] + bar[3] + tol,
        "{name} ({child:?}) overflows preview-find-bar vertically ({bar:?})"
    );
}

fn assert_unclipped(el_info: &rune::ElementInfo, name: &str) {
    let tol = 0.5;
    assert!(
        el_info.visible[2] >= el_info.rect[2] - tol && el_info.visible[3] >= el_info.rect[3] - tol,
        "{name} is clipped: visible {:?} vs rect {:?}",
        el_info.visible,
        el_info.rect
    );
}

struct FindBarCase {
    text_size: u16,
    drawer_width: f32,
    partial: bool,
    expect_stacked: bool,
}

fn verify_find_bar_case(case: FindBarCase) {
    use strata_kit::look::LookParams;

    let mut drawer = DrawerState::new();
    drawer.open_at_once();
    drawer.set_manual_width(&R, case.drawer_width);
    drawer.start_find("0123456789");
    let look = Look::fallback(false).with_params(&LookParams {
        text_size: case.text_size,
        animations: false,
        ..LookParams::default()
    });
    let host = LayoutHost {
        drawer,
        view: FakeFindView {
            status: Some(FindStatus {
                current: Some(1),
                total: 94_466,
            }),
            partial: case.partial,
            queries: Vec::new(),
            steps: Vec::new(),
            ended: false,
        },
        look,
    };
    let mut rt = Runtime::new(host, layout_host_view, (1200.0, 600.0), Env::default());
    rt.frame(0.0);
    rt.settle_all();
    rt.frame(1.0 / 60.0);

    let bar = element_rect(&rt, "preview-find-bar");
    let drawer_rect = element_rect(&rt, "preview-drawer");
    assert!(
        bar[0] >= drawer_rect[0] - 0.5 && bar[0] + bar[2] <= drawer_rect[0] + drawer_rect[2] + 0.5,
        "bar ({bar:?}) must stay inside drawer ({drawer_rect:?})"
    );

    let input = input_element(&rt);
    assert!(
        input.rect[2] >= 80.0,
        "text_size={} drawer={}: input width collapsed to {:.1}",
        case.text_size,
        case.drawer_width,
        input.rect[2]
    );
    assert_within_bar(bar, input.rect, "text-input#input");
    assert_unclipped(&input, "text-input#input");

    for key in [
        "preview-find-field",
        "preview-find-status",
        "preview-find-previous",
        "preview-find-next",
        "preview-find-close",
    ] {
        let info = find_element(&rt, key);
        assert_within_bar(bar, info.rect, key);
        assert_unclipped(&info, key);
    }
    if case.partial {
        assert_within_bar(
            bar,
            element_rect(&rt, "preview-find-partial"),
            "preview-find-partial",
        );
    }

    let field = element_rect(&rt, "preview-find-field");
    let prev = element_rect(&rt, "preview-find-previous");
    let same_row = (field[1] - prev[1]).abs() < field[3].max(prev[3]) * 0.5;
    assert_eq!(
        same_row, !case.expect_stacked,
        "text_size={} drawer={}: expected stacked={}",
        case.text_size, case.drawer_width, case.expect_stacked
    );

    // Typing into the visible input still reaches HostedPreview::find.
    click_center(&mut rt, "preview-find-field");
    type_text(&mut rt, "z");
    assert!(
        rt.state.drawer.find_query().contains('z'),
        "typing into visible find input must edit the query"
    );
    assert!(
        rt.state
            .view
            .queries
            .last()
            .is_some_and(|q| q.contains('z')),
        "typing into visible find input must dispatch HostedPreview::find"
    );

    // Real pointer clicks reach Previous, Next, and Close.
    click_center(&mut rt, "preview-find-previous");
    click_center(&mut rt, "preview-find-next");
    assert_eq!(
        rt.state.view.steps,
        vec![false, true],
        "text_size={} drawer={}: step buttons must receive clicks",
        case.text_size,
        case.drawer_width
    );

    click_center(&mut rt, "preview-find-close");
    assert!(
        !rt.state.drawer.is_finding() && rt.state.view.ended,
        "text_size={} drawer={}: close button must close find",
        case.text_size,
        case.drawer_width
    );
}

#[test]
fn find_bar_keeps_input_and_controls_usable_in_narrow_drawers_at_large_text() {
    let cases = [
        FindBarCase {
            text_size: 24,
            drawer_width: 300.0,
            partial: false,
            expect_stacked: true,
        },
        FindBarCase {
            text_size: 24,
            drawer_width: 300.0,
            partial: true,
            expect_stacked: true,
        },
        FindBarCase {
            text_size: 32,
            drawer_width: 300.0,
            partial: false,
            expect_stacked: true,
        },
        FindBarCase {
            text_size: 48,
            drawer_width: 300.0,
            partial: true,
            expect_stacked: true,
        },
        FindBarCase {
            text_size: 14,
            drawer_width: 600.0,
            partial: false,
            expect_stacked: false,
        },
    ];
    for case in cases {
        verify_find_bar_case(case);
    }
}

#[test]
fn find_input_keeps_focus_when_status_switches_bar_to_stacked_layout() {
    use strata_kit::look::LookParams;

    let mut drawer = DrawerState::new();
    drawer.open_at_once();
    drawer.set_manual_width(&R, 300.0);
    drawer.start_find("");
    let look = Look::fallback(false).with_params(&LookParams {
        text_size: 13,
        animations: false,
        ..LookParams::default()
    });
    let host = LayoutHost {
        drawer,
        view: FakeFindView {
            status: None,
            partial: false,
            queries: Vec::new(),
            steps: Vec::new(),
            ended: false,
        },
        look,
    };
    let mut rt = Runtime::new(host, layout_host_view, (1200.0, 600.0), Env::default());
    rt.frame(0.0);
    rt.settle_all();
    rt.frame(1.0 / 60.0);

    // Starts single-row while query is empty at text_size=13 in a 300 px drawer.
    let field_before = element_rect(&rt, "preview-find-field");
    let prev_before = element_rect(&rt, "preview-find-previous");
    assert!(
        (field_before[1] - prev_before[1]).abs() < field_before[3].max(prev_before[3]) * 0.5,
        "empty query at default text size should start on a single row"
    );

    // Focus the field and type: the first character produces "Match 1 of 94,466" and stacks the bar.
    click_center(&mut rt, "preview-find-field");
    type_text(&mut rt, "0");
    let field_after = element_rect(&rt, "preview-find-field");
    let prev_after = element_rect(&rt, "preview-find-previous");
    assert!(
        prev_after[1] >= field_after[1] + field_after[3] - 1.0,
        "long match count in a 300 px drawer should stack controls onto the second row"
    );

    // Subsequent typing must still land in the field without re-clicking.
    type_text(&mut rt, "123");
    assert_eq!(
        rt.state.drawer.find_query(),
        "0123",
        "switching between single-row and stacked find bar must keep input focus"
    );
}

#[test]
fn solve_keeps_drawer_floor_when_focused_column_exceeds_room_and_reserved_width_matches() {
    // Oversized focused column (998 px in a 999 px split) must not crush the drawer to 0 px.
    let oversized = ColumnsFit::new(&R, 998.0, 998.0)
        .keep_focused_standard(300.0)
        .standard_column(300.0);
    let solved = solve(&R, &Arrangement::Columns(oversized), 999.0, None);
    assert!(solved.fits);
    assert_eq!(solved.width, 300.0);
    assert_eq!(solved.pane, 300.0);
    assert!(solved.width + R.line <= 999.0);

    // Tight split where room - keep_standard is between hide_below (240) and standard (300).
    let tight = ColumnsFit::new(&R, 500.0, 500.0)
        .keep_focused_standard(300.0)
        .standard_column(300.0);
    let solved_tight = solve(&R, &Arrangement::Columns(tight), 551.0, None);
    assert!(solved_tight.fits);
    assert_eq!(solved_tight.width, 250.0);
    assert_eq!(solved_tight.pane, 250.0);

    // Narrow split where room - keep_standard < hide_below still hides the preview.
    let narrow = ColumnsFit::new(&R, 300.0, 300.0)
        .keep_focused_standard(300.0)
        .standard_column(300.0);
    let solved_narrow = solve(&R, &Arrangement::Columns(narrow), 501.0, None);
    assert!(!solved_narrow.fits);

    // Reserved width matches the solver's divider line + floor for default, scaled, and manual sizes.
    assert_eq!(columns_reserved_width(&R, 300.0, None), 301.0);
    assert_eq!(columns_reserved_width(&R, 450.0, None), 451.0);
    assert_eq!(columns_reserved_width(&R, 210.0, None), 241.0);
    assert_eq!(columns_reserved_width(&R, 300.0, Some(420.0)), 421.0);
    assert_eq!(columns_reserved_width(&R, 300.0, Some(250.0)), 301.0);
}

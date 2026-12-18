// SPDX-License-Identifier: MIT

use std::sync::Arc;

use rune::{Env, Key, KeyEvent, Mods, Runtime, clipboard, el};
use strata_kit::icons::IconName;
use strata_kit::look::{Look, LookParams};

use super::*;
use crate::document_view::{Document, DocumentState, Unit, UnitKind};

const R: DrawerRules = DrawerRules::STRATA;
const DT: f64 = 1.0 / 60.0;

fn in_handler(
    st: DrawerState,
    f: impl FnOnce(&mut DrawerState, &mut rune::Tx) + 'static,
) -> DrawerState {
    let mut rt = Runtime::new(st, |_: &DrawerState, _| el(), (10.0, 10.0), Env::default());
    rt.frame(0.0);
    rt.update(f);
    rt.state.clone()
}
fn look_sized(text_size: u16) -> Look {
    Look::fallback(false).with_params(&LookParams {
        text_size,
        animations: false,
        ..LookParams::default()
    })
}
fn active_el<T>(rt: &Runtime<T>, key: &str) -> rune::ElementInfo {
    rt.elements()
        .into_iter()
        .find(|e| !e.exiting && e.key.as_deref() == Some(key))
        .unwrap_or_else(|| panic!("missing {key}"))
}
fn click_rect<T>(rt: &mut Runtime<T>, r: [f32; 4]) {
    let (x, y) = (r[0] + r[2] / 2.0, r[1] + r[3] / 2.0);
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(DT);
    rt.settle_all();
}
fn type_str<T>(rt: &mut Runtime<T>, text: &str) {
    for ch in text.chars() {
        rt.key(KeyEvent {
            key: Key::Text(ch.to_string()),
            mods: Mods::default(),
        });
        rt.frame(DT);
    }
    rt.settle_all();
}
fn overlaps(a: [f32; 4], b: [f32; 4]) -> bool {
    a[2] > 0.5
        && a[3] > 0.5
        && b[2] > 0.5
        && b[3] > 0.5
        && a[0] < b[0] + b[2] - 0.5
        && a[0] + a[2] > b[0] + 0.5
        && a[1] < b[1] + b[3] - 0.5
        && a[1] + a[3] > b[1] + 0.5
}

#[derive(Default)]
struct FakePreview {
    status: Option<FindStatus>,
    partial: bool,
    queries: Vec<String>,
    steps: Vec<bool>,
    ended: bool,
    view: Option<DocumentView>,
    wrap: Option<bool>,
    searchable: bool,
}
impl HostedPreview for FakePreview {
    fn document_view(&self) -> Option<DocumentView> {
        self.view
    }
    fn wrap(&self) -> Option<bool> {
        self.wrap
    }
    fn searchable(&self) -> bool {
        self.searchable
    }
    fn find(&mut self, q: &str) {
        self.queries.push(q.to_owned());
        if !q.is_empty() && self.status.is_none() {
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

struct DrawerHost {
    drawer: DrawerState,
    preview: FakePreview,
    header: Option<HeaderInfo>,
    look: Look,
    placeholder: Option<&'static str>,
    loaded: bool,
    overlay_open: bool,
    overlay_hits: u32,
    closed: bool,
    focus_events: Vec<bool>,
    arrangement: Arrangement,
    slot_presses: u32,
    covered: bool,
    suspends: Vec<bool>,
}
impl DrawerHost {
    fn open(look: Look) -> Self {
        let mut drawer = DrawerState::new();
        drawer.open_at_once();
        Self {
            drawer,
            preview: FakePreview::default(),
            header: None,
            look,
            placeholder: None,
            loaded: true,
            overlay_open: false,
            overlay_hits: 0,
            closed: false,
            focus_events: Vec::new(),
            arrangement: Arrangement::List,
            slot_presses: 0,
            covered: false,
            suspends: Vec::new(),
        }
    }
}

fn mount_drawer(host: DrawerHost, size: (f32, f32)) -> Runtime<DrawerHost> {
    let mut rt = Runtime::new(
        host,
        |h: &DrawerHost, cx| {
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
            let mut d = PreviewDrawer::new(&h.drawer, |h: &mut DrawerHost| &mut h.drawer)
                .arrangement(h.arrangement)
                .covered(h.covered)
                .labels(labels)
                .on_intent(|h, intent, _| match intent {
                    DrawerIntent::Closed => h.closed = true,
                    DrawerIntent::FocusWithin(on) => h.focus_events.push(on),
                    DrawerIntent::EmptySlotPressed => h.slot_presses += 1,
                    DrawerIntent::Suspend(on) => h.suspends.push(on),
                    _ => {}
                });
            if let Some(hdr) = &h.header {
                d = d.header(hdr.clone());
            }
            if let Some(ph) = h.placeholder {
                d = d.placeholder(ph);
            } else {
                let body = if h.loaded {
                    el().key("preview-viewer").focusable(true).w_full().h_full()
                } else {
                    el().key("preview-awaiting").w_full().h_full()
                };
                d = d
                    .hosted(&h.preview, |h: &mut DrawerHost| &mut h.preview)
                    .content(body);
            }
            let base = d.build(
                el().key("files").focusable(true).w_full().h_full(),
                &h.look,
                cx,
            );
            if !h.overlay_open {
                return base;
            }
            let overlay = Some(
                el().key("menu-overlay")
                    .role("button")
                    .absolute(0.0, 0.0)
                    .w(900.0)
                    .h(500.0)
                    .fill(h.look.kit.c.surface_raised)
                    .on_press(|h: &mut DrawerHost| h.overlay_hits += 1),
            );
            rune_kit::root(base, overlay)
        },
        size,
        Env::default(),
    );
    rt.frame(0.0);
    rt.settle_all();
    rt.frame(DT);
    rt
}

#[test]
fn drawer_state_solver_focus_overlay_and_find_close_copy() {
    // Close clears find query, keeps manual width, and clears suspended presentation.
    let mut st = DrawerState::new();
    st.set_manual_width(&R, 480.0);
    let st = in_handler(st, |st, tx| {
        let look = Look::fallback(false);
        st.open(&look, tx);
        st.open_find();
        st.find.query.replace_text("needle");
        st.suspended = true;
        assert!(st.is_suspended());
        st.close(&look, tx);
    });
    assert!(
        !st.is_open()
            && !st.is_finding()
            && !st.is_suspended()
            && st.manual_width() == Some(480.0)
            && st.find_query().is_empty()
    );

    // Reopening find selects prior text.
    let mut st = DrawerState::new();
    st.open_find();
    st.find.query.replace_text("needle");
    st.find.open = false;
    st.open_find();
    assert!(st.find.query.focused && st.find.query.selected() == "needle");

    // Columns solver and reserved width clamping.
    for (focused, room, want) in [
        (998.0, 999.0, Some(300.0)),
        (500.0, 551.0, Some(250.0)),
        (300.0, 501.0, None),
    ] {
        let fit = ColumnsFit::new(&R, focused, focused)
            .keep_focused_standard(300.0)
            .standard_column(300.0);
        let s = solve(&R, &Arrangement::Columns(fit), room, None);
        assert_eq!(s.fits, want.is_some());
        if let Some(w) = want {
            assert!(s.width == w && s.width + R.line <= room);
        }
    }
    assert_eq!(
        (
            columns_reserved_width(&R, 210.0, None),
            columns_reserved_width(&R, 300.0, Some(420.0))
        ),
        (241.0, 421.0)
    );

    // Placeholder disables Open; Enter on Close emits Closed; deferred viewer mount receives owed focus & FocusWithin tracks transitions.
    let mut host = DrawerHost::open(Look::fallback(false));
    host.placeholder = Some("Ready");
    let mut rt = mount_drawer(host, (800.0, 400.0));
    assert!(!active_el(&rt, "preview-open").focusable);
    rt.update(|_, tx| tx.focus("preview-close", true));
    rt.frame(0.0);
    rt.key(KeyEvent {
        key: Key::Enter,
        mods: Mods::default(),
    });
    rt.frame(DT);
    rt.frame(DT);
    assert!(rt.state.closed);

    let mut host = DrawerHost::open(Look::fallback(false));
    host.loaded = false;
    let mut rt = mount_drawer(host, (900.0, 400.0));
    let focused = |rt: &Runtime<DrawerHost>| {
        rt.elements()
            .into_iter()
            .find(|e| e.focused && !e.exiting)
            .and_then(|e| e.key)
    };
    rt.update(|_, tx| tx.focus("files", true));
    rt.frame(DT);
    rt.update(|h, tx| h.drawer.focus_content_when_shown(tx));
    rt.frame(DT);
    assert_eq!(focused(&rt).as_deref(), Some("files"));
    rt.update(|h, _| h.loaded = true);
    rt.frame(DT);
    assert_eq!(
        (focused(&rt).as_deref(), rt.state.focus_events.as_slice()),
        (Some("preview-viewer"), &[true][..])
    );
    for (k, want) in [
        (divider::GRIP_KEY, &[true, false][..]),
        ("preview-close", &[true, false, true][..]),
        ("files", &[true, false, true, false][..]),
    ] {
        rt.update(move |_, tx| tx.focus(k, true));
        rt.frame(0.0);
        assert_eq!(rt.state.focus_events.as_slice(), want);
    }

    // Overlay intercepts divider clicks; closing overlay lets divider resize drawer.
    let mut host = DrawerHost::open(Look::fallback(false));
    host.placeholder = Some("Ready");
    host.overlay_open = true;
    let mut rt = mount_drawer(host, (900.0, 500.0));
    let grip = active_el(&rt, divider::GRIP_KEY).rect;
    let (x, y) = (grip[0] + grip[2] / 2.0, grip[1] + grip[3] / 2.0);
    click_rect(&mut rt, grip);
    assert_eq!(
        (rt.state.overlay_hits, rt.state.drawer.manual_width()),
        (1, None)
    );
    rt.update(|h, _| h.overlay_open = false);
    rt.frame(DT);
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.pointer_move(x - 40.0, y);
    rt.pointer_up(x - 40.0, y);
    rt.frame(DT);
    assert!(rt.state.drawer.manual_width().is_some());

    // Closing find (Esc or close button) preserves matched document selection for copy.
    struct FindHost {
        drawer: DrawerState,
        doc: DocumentState,
        look: Look,
    }
    for by_button in [false, true] {
        let mut drawer = DrawerState::new();
        drawer.open_at_once();
        let doc = DocumentState::new(Arc::new(Document::new(vec![
            Unit::new(UnitKind::Paragraph, "First needle here."),
            Unit::new(UnitKind::Paragraph, "Second NEEDLE here."),
        ])))
        .key("preview-document");
        let mut rt = Runtime::new(
            FindHost {
                drawer,
                doc,
                look: Look::fallback(false),
            },
            |h: &FindHost, cx| {
                let body =
                    crate::document_view::DocumentView::new(|h: &FindHost| &h.doc, |h| &mut h.doc)
                        .build(h, &h.look, cx);
                PreviewDrawer::new(&h.drawer, |h: &mut FindHost| &mut h.drawer)
                    .hosted(&h.doc, |h: &mut FindHost| &mut h.doc)
                    .content(body)
                    .build(el().key("files").focusable(true), &h.look, cx)
            },
            (900.0, 500.0),
            Env::default(),
        );
        rt.poll = Some(|h, t, tx| h.doc.tick(t) | h.doc.flush(tx));
        let clip = clipboard::memory();
        rt.use_clipboard(&clip);
        rt.frame(0.0);
        rt.settle_all();
        rt.update(|h, _| {
            h.drawer.start_find("needle");
            h.doc.find("needle");
            h.doc.find_step(true);
        });
        rt.frame(DT);
        rt.settle_all();
        if by_button {
            let r = rt
                .elements()
                .into_iter()
                .find(|e| e.path.ends_with("/preview-find-close"))
                .unwrap()
                .rect;
            click_rect(&mut rt, r);
        } else {
            rt.key(KeyEvent {
                key: Key::Escape,
                mods: Mods::default(),
            });
            rt.frame(DT);
            rt.settle_all();
        }
        assert_eq!(rt.selected_text().as_deref(), Some("NEEDLE"));
        rt.key(KeyEvent {
            key: Key::Command('c'),
            mods: Mods {
                cmd: true,
                ctrl: true,
                ..Mods::default()
            },
        });
        rt.frame(DT);
        assert_eq!(clip.text().as_deref().map(String::as_str), Some("NEEDLE"));
    }
}

#[test]
fn find_bar_responsive_focus_header_details_a11y_and_divider_caption() {
    // Wide find bar stays single-row; narrow wraps to stacked while preserving focus and wiring partial/prev/next/close.
    let mut wide = DrawerHost::open(look_sized(14));
    wide.drawer.set_manual_width(&R, 600.0);
    wide.drawer.start_find("0123456789");
    wide.preview.searchable = true;
    let rt_w = mount_drawer(wide, (1200.0, 600.0));
    let (wf, wp) = (
        active_el(&rt_w, "preview-find-field").rect,
        active_el(&rt_w, "preview-find-previous").rect,
    );
    assert!((wf[1] - wp[1]).abs() < wf[3].max(wp[3]) * 0.5);

    let mut host = DrawerHost::open(look_sized(13));
    host.drawer.set_manual_width(&R, 300.0);
    host.drawer.start_find("");
    host.preview.searchable = true;
    host.preview.partial = true;
    host.preview.status = Some(FindStatus {
        current: Some(1),
        total: 94_466,
    });
    let mut rt = mount_drawer(host, (1200.0, 600.0));
    let f0 = active_el(&rt, "preview-find-field").rect;
    click_rect(&mut rt, f0);
    type_str(&mut rt, "0");
    let (f1, p1) = (
        active_el(&rt, "preview-find-field").rect,
        active_el(&rt, "preview-find-previous").rect,
    );
    assert!(p1[1] >= f1[1] + f1[3] - 1.0 && active_el(&rt, "preview-find-partial").rect[2] > 0.0);
    type_str(&mut rt, "123");
    assert_eq!(rt.state.drawer.find_query(), "0123");
    let (pr, nr) = (
        active_el(&rt, "preview-find-previous").rect,
        active_el(&rt, "preview-find-next").rect,
    );
    click_rect(&mut rt, pr);
    click_rect(&mut rt, nr);
    assert_eq!(rt.state.preview.steps, [false, true]);
    let cr = active_el(&rt, "preview-find-close").rect;
    click_rect(&mut rt, cr);
    assert!(!rt.state.drawer.is_finding() && rt.state.preview.ended);

    // Header adapts visible details, exposes a11y descriptions without middots, and keeps divider caption clear.
    let details = ["27.6 kB", "Just now", "text/plain"];
    let build_hdr = |text_size: u16, width: f32| {
        let look = look_sized(text_size);
        let mut host = DrawerHost::open(look.clone());
        host.drawer.set_manual_width(&R, width);
        host.header = Some(
            HeaderInfo::new("rich.md")
                .icon(look.icon(IconName::FileText))
                .details(details),
        );
        host.preview.view = Some(DocumentView::Rendered);
        host.preview.wrap = Some(true);
        host.preview.searchable = true;
        mount_drawer(host, (1200.0, 600.0))
    };
    let count_dets = |rt: &Runtime<DrawerHost>| {
        rt.elements()
            .into_iter()
            .filter(|e| {
                !e.exiting
                    && e.key.as_deref().is_some_and(|k| {
                        k.starts_with("preview-detail-") && !k.starts_with("preview-detail-sep-")
                    })
            })
            .count()
    };
    let mut rt = build_hdr(13, 520.0);
    assert!(count_dets(&build_hdr(24, 300.0)) < 3 && count_dets(&rt) == 3);

    let tree = rt.accessibility_tree();
    for (idx, (label, desc)) in [
        ("27.6 kB", "Size"),
        ("Just now", "Modified"),
        ("text/plain", "Type"),
    ]
    .into_iter()
    .enumerate()
    {
        let key = format!("preview-detail-{idx}");
        let (_, n) = tree
            .nodes
            .iter()
            .find(|(_, n)| n.author_id() == Some(key.as_str()))
            .unwrap();
        assert_eq!((n.label(), n.description()), (Some(label), Some(desc)));
    }
    assert!(tree.nodes.iter().all(|(_, n)| {
        n.label() != Some("·")
            && !n
                .author_id()
                .is_some_and(|id| id.starts_with("preview-detail-sep-"))
    }));

    rt.update(|h, _| h.drawer.start_find("needle"));
    rt.frame(DT);
    rt.settle_all();
    let grip = active_el(&rt, divider::GRIP_KEY).rect;
    rt.pointer_move(grip[0] + grip[2] / 2.0, grip[1] + grip[3] / 2.0);
    for _ in 0..35 {
        rt.frame(DT);
    }
    let (caption, header) = (
        active_el(&rt, "preview-divider-caption").rect,
        active_el(&rt, "preview-header").rect,
    );
    assert!(
        caption[1] >= header[1] + header[3] - 0.5
            && !overlaps(caption, active_el(&rt, "preview-find-bar").rect)
    );
}

#[test]
fn narrow_columns_slot_explains_hidden_content() {
    let hint = DrawerLabels::default().narrow;
    // A 501 pt split leaves 200 pt beside a 300 pt focused column, below the 240 pt threshold.
    for (width, placeholder, open, want) in [
        (501.0, false, true, true),
        (501.0, true, true, false),
        (501.0, false, false, false),
        (1200.0, false, true, false),
    ] {
        let mut host = DrawerHost::open(Look::fallback(false));
        host.arrangement = Arrangement::Columns(
            ColumnsFit::new(&R, 300.0, 300.0)
                .keep_focused_standard(300.0)
                .standard_column(300.0),
        );
        host.placeholder = placeholder.then_some("No preview for this selection");
        if !open {
            host.drawer = DrawerState::new();
            host.drawer.reserve(true);
        }
        let mut rt = mount_drawer(host, (width, 400.0));
        let case = (width, placeholder, open);
        let announced = rt
            .accessibility_tree()
            .nodes
            .iter()
            .any(|(_, n)| n.value() == Some(hint.as_str()));
        assert_eq!(announced, want, "{case:?}");
        if want {
            let rect = active_el(&rt, "preview-narrow-hint").rect;
            click_rect(&mut rt, rect);
            assert_eq!(rt.state.slot_presses, 1, "{case:?}");
        }
    }
}

#[test]
fn a_covered_drawer_gives_way_and_comes_back_as_it_was() {
    let shows = |rt: &Runtime<DrawerHost>| {
        rt.elements()
            .into_iter()
            .any(|e| e.key.as_deref() == Some("preview-viewer") && !e.exiting)
    };
    // The fit verdict is committed from layout, a frame after the build that changed it.
    let settle = |rt: &mut Runtime<DrawerHost>| {
        for _ in 0..3 {
            rt.frame(DT);
            rt.settle_all();
        }
    };
    let mut rt = mount_drawer(DrawerHost::open(Look::fallback(false)), (900.0, 400.0));
    assert!(shows(&rt));
    rt.state.suspends.clear();

    // Another pane takes the slot: the preview is suspended, not closed.
    rt.state.covered = true;
    settle(&mut rt);
    assert!(!shows(&rt));
    assert_eq!(rt.state.suspends.last(), Some(&true));
    assert!(rt.state.drawer.is_open() && !rt.state.closed);

    rt.state.covered = false;
    settle(&mut rt);
    assert!(shows(&rt));
    assert_eq!(rt.state.suspends.last(), Some(&false));
}

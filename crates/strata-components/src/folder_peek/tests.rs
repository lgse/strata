// SPDX-License-Identifier: MIT

use std::rc::Rc;

use super::*;
use crate::collection::element::{RestReport, RestView};
use crate::contract::{EntryId, EntryKind, ListEntry, ListSource, Rect};

const VIEWPORT: Rect = Rect::new(200.0, 50.0, 600.0, 500.0);

fn tile(x: f32) -> Rect {
    Rect::new(x, 100.0, 120.0, 96.0)
}

fn report(id: u64, inside: bool) -> RestReport {
    RestReport {
        collection: Rc::from("files"),
        id: EntryId::new(id),
        inside,
        row: tile(200.0),
        viewport: VIEWPORT,
    }
}

#[test]
fn placement_and_peek_state_transitions() {
    assert_eq!(
        place(
            Rect::new(0.0, 0.0, 250.0, 24.0),
            Rect::new(0.0, 0.0, 250.0, 400.0)
        ),
        None
    );
    let tight = Rect::new(32.0, 0.0, 260.0, 400.0);
    let placed = place(Rect::new(32.0, 50.0, 698.0, 24.0), tight).unwrap();
    assert!(
        placed.side == Side::Over && placed.x >= tight.x && placed.x + WIDTH <= tight.x + tight.w
    );

    let mut st = PeekState::new();
    assert_eq!(
        st.open(
            "files",
            EntryId::new(1),
            Origin::Keyboard,
            tile(200.0),
            VIEWPORT
        ),
        Change::None
    );
    st.set_enabled(true);

    // Hover handoff across folder & card, ignore underlying rows while on card, replace with higher serial.
    assert_eq!(st.row_rest(&report(1, true)), Change::Opened);
    assert!(st.is_anchor("files", EntryId::new(1)) && !st.is_anchor("other", EntryId::new(1)));
    assert_eq!(
        (
            st.card_rest(true),
            st.row_rest(&report(2, true)),
            st.row_rest(&report(1, false)),
            st.card_rest(false)
        ),
        (Change::None, Change::None, Change::None, Change::Closed)
    );

    st.row_rest(&report(1, true));
    let s1 = st.target().unwrap().serial;
    assert_eq!(st.row_rest(&report(2, true)), Change::Opened);
    assert!(st.target().unwrap().serial > s1 && st.target().unwrap().folder == EntryId::new(2));
    assert_eq!(
        (
            st.row_rest(&report(1, false)),
            st.row_rest(&report(2, false))
        ),
        (Change::None, Change::Closed)
    );

    // Disable, keyboard toggle, cover, view change, sideways anchor move, and viewport constrain.
    st.row_rest(&report(1, true));
    assert!(
        st.set_enabled(false)
            && st.target().is_none()
            && st.row_rest(&report(2, true)) == Change::None
    );
    st.set_enabled(true);

    let id = EntryId::new(1);
    assert_eq!(
        st.toggle("files", id, tile(200.0), VIEWPORT),
        Change::Opened
    );
    assert_eq!(
        (
            st.target().unwrap().origin,
            st.card_rest(false),
            st.row_rest(&report(1, false))
        ),
        (Origin::Keyboard, Change::None, Change::None)
    );
    assert_eq!(
        st.toggle("files", id, tile(200.0), VIEWPORT),
        Change::Closed
    );
    st.toggle("files", id, tile(200.0), VIEWPORT);
    assert!(st.close() && !st.close());

    st.row_rest(&report(1, true));
    assert_eq!(
        (
            st.set_covered(true),
            st.row_rest(&report(2, true)),
            st.set_covered(false),
            st.row_rest(&report(2, true))
        ),
        (Change::Closed, Change::None, Change::None, Change::Opened)
    );

    let view = |c: &str, ids: &[u64]| RestView {
        collection: Rc::from(c),
        visible: ids.iter().map(|&i| EntryId::new(i)).collect(),
    };
    assert_eq!(
        (
            st.view(&view("files", &[1, 2])),
            st.view(&view("other", &[7])),
            st.view(&view("files", &[])),
            st.view(&view("files", &[3, 4]))
        ),
        (Change::None, Change::None, Change::None, Change::Closed)
    );

    st.row_rest(&report(1, true));
    let ax = st.placement().unwrap().x;
    assert_eq!(
        (
            st.anchor_drawn(ax),
            st.anchor_drawn(ax + 0.25),
            st.anchor_drawn(ax - 40.0)
        ),
        (Change::None, Change::None, Change::Closed)
    );

    let (lvp, row) = (
        Rect::new(32.0, 50.0, 368.0, 350.0),
        Rect::new(32.0, 80.0, 698.0, 28.0),
    );
    assert_eq!(st.open("list", id, Origin::Hover, row, lvp), Change::Opened);
    assert_eq!(
        (
            st.constrain(Rect::new(32.0, 50.0, 500.0, 350.0)),
            st.constrain(Rect::new(32.0, 50.0, 300.0, 350.0))
        ),
        (Change::None, Change::Closed)
    );
    assert_eq!(st.open("list", id, Origin::Hover, row, lvp), Change::Opened);
    assert_eq!(
        st.constrain(Rect::new(32.0, 50.0, 248.0, 350.0)),
        Change::Closed
    );
}

#[test]
fn mounted_slide_directions_mid_slide_click_switch_close_and_reduced_motion() {
    struct SlideHost {
        peek: PeekState,
        entries: crate::contract::ListSource,
        look: Look,
        opened: Vec<EntryId>,
    }
    fn slide_view(s: &SlideHost, cx: &mut rune::Cx<SlideHost>) -> El {
        let mut layer = Vec::new();
        let mut page = rune::col().size(800.0, 600.0);
        if let Some(p) = s.peek.placement() {
            page = page.child(
                rune::el()
                    .key(anchor_key("files"))
                    .pin(Some(p.x), Some(100.0), None, None)
                    .size(0.0, 28.0)
                    .transition(rune::Transition::none())
                    .frame_motion(rune::Anim::INSTANT),
            );
        }
        FolderPeek::new(
            |s: &SlideHost| &s.peek,
            |s: &mut SlideHost| &mut s.peek,
            |s: &SlideHost| PeekContents::new("Folder", &PeekStatus::Ready, &s.entries),
            |s: &SlideHost| &s.look,
        )
        .on_open(|s: &mut SlideHost, target, _| s.opened.push(target.folder))
        .card(s, cx, &mut layer);
        rune_kit::root(page, layer)
    }
    let mount = |animations: bool, reduced: bool| {
        let mut look = Look::fallback(false);
        look.animations = animations;
        let mut peek = PeekState::new();
        peek.set_enabled(true);
        let entries = crate::contract::ListSource::new(vec![crate::contract::ListEntry::new(
            EntryId::new(10),
            "notes.txt",
            crate::contract::EntryKind::File,
            "file",
        )]);
        let mut rt = rune::Runtime::new(
            SlideHost {
                peek,
                entries,
                look,
                opened: Vec::new(),
            },
            slide_view,
            (800.0, 600.0),
            rune::Env::new(false, 1.0),
        );
        rt.set_system_reduced_motion(reduced);
        rt.frame(0.0);
        rt
    };
    let key = card_key("files");
    let live = |rt: &rune::Runtime<SlideHost>| {
        rt.elements()
            .into_iter()
            .find(|e| !e.exiting && e.key.as_deref() == Some(key.as_str()))
    };

    let vp = Rect::new(0.0, 0.0, 800.0, 600.0);
    let (left_tile, right_tile, wide_row) = (
        Rect::new(40.0, 100.0, 120.0, 96.0),
        Rect::new(640.0, 100.0, 120.0, 96.0),
        Rect::new(0.0, 100.0, 760.0, 28.0),
    );

    // 1. Slide directions (Right, Left, Over) settle cleanly after 150ms.
    for (id, item, origin, side, dir) in [
        (1, left_tile, Origin::Hover, Side::Right, 1.0_f32),
        (2, right_tile, Origin::Hover, Side::Left, -1.0_f32),
        (3, wide_row, Origin::Keyboard, Side::Over, 1.0_f32),
    ] {
        let mut rt = mount(true, false);
        rt.update(|s, _| {
            assert_eq!(
                s.peek.open("files", EntryId::new(id), origin, item, vp),
                Change::Opened
            )
        });
        assert!(rt.state.peek.placement().unwrap().side == side && rt.frame(0.0));
        let c0 = live(&rt).unwrap();
        let tx = c0.target[0];
        assert!((tx - c0.rect[0]) * dir > 8.0 && c0.opacity < 0.1 && rt.frame(0.05));
        let c50 = live(&rt).unwrap();
        assert!((c50.rect[0] - c0.rect[0]) * dir > 0.0 && (tx - c50.rect[0]) * dir > 0.0);
        rt.frame(0.11);
        let settled = live(&rt).unwrap();
        assert!(
            (settled.rect[0] - tx).abs() < 0.1
                && (settled.opacity - 1.0).abs() < 1e-3
                && !settled.moving
                && !rt.frame(1.0 / 60.0)
        );
    }

    // 2. Mid-slide click reaches the card.
    let mut hit = mount(true, false);
    hit.update(|s, _| {
        s.peek
            .open("files", EntryId::new(1), Origin::Hover, left_tile, vp);
    });
    hit.frame(0.0);
    hit.frame(0.05);
    let m = live(&hit).unwrap().rect;
    hit.pointer_down(m[0] + m[2] * 0.5, m[1] + m[3] * 0.5);
    hit.pointer_up(m[0] + m[2] * 0.5, m[1] + m[3] * 0.5);
    hit.frame(1.0 / 60.0);
    assert_eq!(hit.state.opened, [EntryId::new(1)]);

    // 3. Switching folders mounts 1 card, settles, and closing exits cleanly.
    let mut rt = mount(true, false);
    rt.update(|s, _| {
        s.peek
            .open("files", EntryId::new(1), Origin::Hover, left_tile, vp);
    });
    rt.frame(0.0);
    rt.frame(0.16);
    rt.update(|s, _| {
        assert_eq!(
            s.peek
                .open("files", EntryId::new(2), Origin::Hover, right_tile, vp),
            Change::Opened
        )
    });
    rt.frame(0.0);
    assert_eq!(
        rt.elements()
            .iter()
            .filter(|e| !e.exiting && e.key.as_deref() == Some(key.as_str()))
            .count(),
        1
    );
    for _ in 0..90 {
        if !rt.frame(1.0 / 60.0) {
            break;
        }
    }
    assert!((live(&rt).unwrap().rect[0] - rt.state.peek.placement().unwrap().x).abs() < 0.5);
    rt.update(|s, _| assert!(s.peek.close()));
    assert!(rt.frame(0.0));
    rt.frame(0.16);
    rt.frame(1.0 / 60.0);
    assert!(
        rt.elements()
            .iter()
            .all(|e| e.key.as_deref() != Some(key.as_str()))
            && !rt.frame(1.0 / 60.0)
    );

    // 4. Animations off & reduced motion snap and unmount immediately.
    for (animations, reduced) in [(false, false), (true, true)] {
        let mut rt = mount(animations, reduced);
        rt.update(|s, _| {
            assert_eq!(
                s.peek
                    .open("files", EntryId::new(1), Origin::Hover, left_tile, vp),
                Change::Opened
            )
        });
        assert!(!rt.frame(0.0));
        let card = live(&rt).unwrap();
        assert!(
            (card.rect[0] - card.target[0]).abs() < 0.1
                && (card.opacity - 1.0).abs() < 1e-3
                && !card.moving
        );
        rt.update(|s, _| assert!(s.peek.close()));
        rt.frame(0.0);
        rt.frame(1.0 / 60.0);
        assert!(
            rt.elements()
                .iter()
                .all(|e| e.key.as_deref() != Some(key.as_str()))
                && !rt.frame(1.0 / 60.0)
        );
    }

    // 5. Hidden entries inside a peek card dim at hidden_opacity without double-dimming icons.
    let mut hidden_file = ListEntry::new(EntryId::new(11), ".env", EntryKind::File, "");
    hidden_file.hidden = true;
    let mut hidden_dir = ListEntry::new(EntryId::new(12), ".git", EntryKind::Folder, "");
    hidden_dir.hidden = true;
    let entries = ListSource::new(vec![
        ListEntry::new(EntryId::new(10), "notes.txt", EntryKind::File, ""),
        hidden_file,
        hidden_dir,
    ]);
    let mut look = Look::fallback(false);
    look.animations = false;
    let mut peek = PeekState::new();
    peek.set_enabled(true);
    let mut rt = rune::Runtime::new(
        SlideHost {
            peek,
            look,
            entries,
            opened: Vec::new(),
        },
        slide_view,
        (800.0, 600.0),
        rune::Env::new(false, 1.0),
    );
    rt.update(|s, _| {
        s.peek
            .open("files", EntryId::new(1), Origin::Hover, left_tile, vp);
    });
    rt.frame(0.0);
    let hidden_op = strata_kit::slots::collection::hidden_opacity(&rt.state.look);
    let file_op = strata_kit::slots::collection::file_icon_opacity(&rt.state.look);
    let peek_op = |id: u64, key: Option<&str>| {
        let row = format!("peek-row-{id}");
        rt.elements()
            .into_iter()
            .find(|e| {
                !e.exiting
                    && match key {
                        Some(k) => {
                            e.path.contains(&format!("{row}/")) && e.key.as_deref() == Some(k)
                        }
                        None => e.key.as_deref() == Some(row.as_str()),
                    }
            })
            .expect("peek element")
            .opacity
    };
    assert!((peek_op(10, None) - 1.0).abs() < 1e-4);
    assert!((peek_op(10, Some(crate::thumbnails::GLYPH)) - file_op).abs() < 1e-4);
    assert!((peek_op(11, None) - hidden_op).abs() < 1e-4);
    assert!((peek_op(11, Some(crate::thumbnails::GLYPH)) - hidden_op).abs() < 1e-4);
    assert!((peek_op(12, None) - hidden_op).abs() < 1e-4);
    assert!((peek_op(12, Some(crate::thumbnails::GLYPH)) - hidden_op).abs() < 1e-4);
}

// SPDX-License-Identifier: MIT

//! The placement rule and the state's transitions.

use std::rc::Rc;

use super::*;
use crate::collection::element::{RestReport, RestView};
use crate::contract::{EntryId, Rect};

/// A viewport at x 200, 600 wide (to 800), in window points.
const VIEWPORT: Rect = Rect::new(200.0, 50.0, 600.0, 500.0);

fn tile(x: f32) -> Rect {
    Rect::new(x, 100.0, 120.0, 96.0)
}

// preview/quick-preview/folder-peek: "A viewport narrower than 256 px opens no peek."
#[test]
fn a_viewport_narrower_than_the_card_opens_no_peek() {
    let narrow = Rect::new(0.0, 0.0, 250.0, 400.0);
    assert_eq!(place(Rect::new(0.0, 0.0, 250.0, 24.0), narrow), None);
    let fits = Rect::new(0.0, 0.0, 262.0, 400.0);
    assert!(place(Rect::new(0.0, 0.0, 262.0, 24.0), fits).is_some());
    // When viewport width is in [WIDTH, WIDTH + MARGIN), Side::Over must still stay >= viewport.x.
    let tight = Rect::new(32.0, 0.0, 260.0, 400.0);
    let placed = place(Rect::new(32.0, 50.0, 698.0, 24.0), tight).expect("fits at 260 px");
    assert_eq!(placed.side, Side::Over);
    assert!(
        placed.x >= tight.x && placed.x + WIDTH <= tight.x + tight.w,
        "placed card {placed:?} must stay inside tight viewport {tight:?}"
    );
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

fn on() -> PeekState {
    let mut st = PeekState::new();
    st.set_enabled(true);
    st
}

#[test]
fn a_hover_peek_stays_while_its_folder_or_its_card_holds_the_pointer() {
    let mut st = on();
    assert_eq!(st.row_rest(&report(1, true)), Change::Opened);
    assert!(st.is_anchor("files", EntryId::new(1)));
    assert!(!st.is_anchor("other", EntryId::new(1)));
    // Onto the card before the folder's leave arrives, then the leave.
    assert_eq!(st.card_rest(true), Change::None);
    assert_eq!(st.row_rest(&report(1, false)), Change::None);
    // Back onto the folder, then off the card: still open.
    assert_eq!(st.row_rest(&report(1, true)), Change::None);
    assert_eq!(st.card_rest(false), Change::None);
    // Off both.
    assert_eq!(st.row_rest(&report(1, false)), Change::Closed);
    assert_eq!(st.target(), None);
}

#[test]
fn a_row_under_the_card_opens_nothing_while_the_card_holds_the_pointer() {
    let mut st = on();
    st.row_rest(&report(1, true));
    st.card_rest(true);
    assert_eq!(st.row_rest(&report(2, true)), Change::None);
    assert_eq!(st.target().unwrap().folder, EntryId::new(1));
}

#[test]
fn resting_on_another_folder_replaces_the_peek_with_a_new_serial() {
    let mut st = on();
    st.row_rest(&report(1, true));
    let first = st.target().unwrap().serial;
    assert_eq!(st.row_rest(&report(2, true)), Change::Opened);
    let t = st.target().unwrap();
    assert_eq!((t.folder, t.origin), (EntryId::new(2), Origin::Hover));
    assert!(t.serial > first);
    // The first folder's late leave changes nothing.
    assert_eq!(st.row_rest(&report(1, false)), Change::None);
}

#[test]
fn peeking_off_closes_the_peek_and_hears_no_reports() {
    let mut st = on();
    st.row_rest(&report(1, true));
    assert!(st.set_enabled(false));
    assert_eq!(st.row_rest(&report(2, true)), Change::None);
    assert_eq!(st.target(), None);
    let mut off = PeekState::new();
    assert_eq!(
        off.open(
            "files",
            EntryId::new(1),
            Origin::Keyboard,
            tile(200.0),
            VIEWPORT
        ),
        Change::None,
        "off by default"
    );
}

#[test]
fn the_keyboard_peek_toggles_ignores_the_pointer_leaving_and_closes_first_on_escape() {
    let mut st = on();
    let id = EntryId::new(1);
    assert_eq!(
        st.toggle("files", id, tile(200.0), VIEWPORT),
        Change::Opened
    );
    assert_eq!(st.target().unwrap().origin, Origin::Keyboard);
    assert_eq!(st.card_rest(false), Change::None);
    assert_eq!(st.row_rest(&report(1, false)), Change::None);
    assert_eq!(
        st.toggle("files", id, tile(200.0), VIEWPORT),
        Change::Closed
    );
    st.toggle("files", id, tile(200.0), VIEWPORT);
    assert!(st.close(), "an Escape step");
    assert!(!st.close(), "nothing left: the next step runs");
}

#[test]
fn a_covered_collection_closes_its_peek_and_opens_none() {
    let mut st = on();
    st.row_rest(&report(1, true));
    assert_eq!(st.set_covered(true), Change::Closed);
    assert_eq!(st.row_rest(&report(2, true)), Change::None);
    assert_eq!(st.target(), None);
    assert_eq!(st.set_covered(false), Change::None);
    assert_eq!(st.row_rest(&report(2, true)), Change::Opened);
}

#[test]
fn a_peek_whose_folder_leaves_the_view_closes() {
    let view = |collection: &str, ids: &[u64]| RestView {
        collection: Rc::from(collection),
        visible: ids.iter().map(|&i| EntryId::new(i)).collect(),
    };
    let mut st = on();
    st.toggle("files", EntryId::new(1), tile(200.0), VIEWPORT);
    assert_eq!(st.view(&view("files", &[1, 2, 3])), Change::None);
    assert_eq!(
        st.view(&view("other", &[7])),
        Change::None,
        "another collection"
    );
    assert_eq!(
        st.view(&view("files", &[])),
        Change::None,
        "a listing read again shows no rows for a frame"
    );
    assert_eq!(st.view(&view("files", &[2, 3, 4])), Change::Closed);
    assert_eq!(st.target(), None);
}

#[test]
fn a_peek_whose_anchor_moved_sideways_closes() {
    let mut st = on();
    st.row_rest(&report(1, true));
    let anchor = st.placement().unwrap().x;
    assert_eq!(st.anchor_drawn(anchor), Change::None, "where it opened");
    assert_eq!(st.anchor_drawn(anchor + 0.25), Change::None, "rounding");
    assert_eq!(st.anchor_drawn(anchor - 40.0), Change::Closed);
    assert_eq!(st.target(), None);
}

#[test]
fn constrain_closes_an_open_peek_when_viewport_shrinks_below_card_or_clips_it() {
    let mut st = on();
    let list_vp = Rect::new(32.0, 50.0, 368.0, 350.0);
    let row = Rect::new(32.0, 80.0, 698.0, 28.0);
    assert_eq!(
        st.open("list", EntryId::new(1), Origin::Hover, row, list_vp),
        Change::Opened
    );
    assert_eq!(st.constrain(list_vp), Change::None, "fits at opening size");
    assert_eq!(
        st.constrain(Rect::new(32.0, 50.0, 500.0, 350.0)),
        Change::None,
        "wider viewport still holds the placed card"
    );
    // Narrowing past the card's right edge while still >= 256 px closes rather than clipping.
    assert_eq!(
        st.constrain(Rect::new(32.0, 50.0, 300.0, 350.0)),
        Change::Closed
    );
    assert_eq!(st.target(), None);

    // Narrowing below 256 px also closes an open peek.
    assert_eq!(
        st.open("list", EntryId::new(1), Origin::Hover, row, list_vp),
        Change::Opened
    );
    assert_eq!(
        st.constrain(Rect::new(32.0, 50.0, 248.0, 350.0)),
        Change::Closed
    );
    assert_eq!(st.target(), None);
}

struct SlideHost {
    peek: PeekState,
    entries: crate::contract::ListSource,
    look: Look,
    opened: Vec<EntryId>,
}

fn slide_peek() -> FolderPeek<SlideHost> {
    FolderPeek::new(
        |s: &SlideHost| &s.peek,
        |s: &mut SlideHost| &mut s.peek,
        |s: &SlideHost| PeekContents::new("Folder", &PeekStatus::Ready, &s.entries),
        |s: &SlideHost| &s.look,
    )
    .on_open(|s: &mut SlideHost, target, _| s.opened.push(target.folder))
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
    slide_peek().card(s, cx, &mut layer);
    rune_kit::root(page, layer)
}

fn slide_runtime(animations: bool, system_reduced_motion: bool) -> rune::Runtime<SlideHost> {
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
    rt.set_system_reduced_motion(system_reduced_motion);
    rt.frame(0.0);
    rt
}

fn live_card(rt: &rune::Runtime<SlideHost>) -> Option<rune::ElementInfo> {
    let key = card_key("files");
    rt.elements()
        .into_iter()
        .find(|el| !el.exiting && el.key.as_deref() == Some(key.as_str()))
}

#[test]
fn opening_right_of_anchor_slides_rightward_over_150_ms_and_settles_idle() {
    let vp = Rect::new(0.0, 0.0, 800.0, 600.0);
    let left_tile = Rect::new(40.0, 100.0, 120.0, 96.0);
    let mut rt = slide_runtime(true, false);

    rt.update(|s, _| {
        assert_eq!(
            s.peek
                .open("files", EntryId::new(1), Origin::Hover, left_tile, vp),
            Change::Opened
        );
    });
    assert_eq!(rt.state.peek.placement().unwrap().side, Side::Right);

    assert!(rt.frame(0.0), "slide animation should be active on frame 0");
    let at_0 = live_card(&rt).expect("card mounted");
    let target_x = at_0.target[0];
    assert!(
        at_0.rect[0] < target_x - 8.0,
        "Side::Right must start to the left of its final position to slide rightward: rect={:?} target={:?}",
        at_0.rect,
        at_0.target
    );
    assert!(
        at_0.opacity < 0.1,
        "card starts faded at frame 0, got {}",
        at_0.opacity
    );

    assert!(rt.frame(0.05), "still sliding at 50 ms");
    let at_50 = live_card(&rt).expect("card at 50 ms");
    assert!(
        at_50.rect[0] > at_0.rect[0] && at_50.rect[0] < target_x,
        "card must advance rightward at 50 ms: start={} at_50={} target={target_x}",
        at_0.rect[0],
        at_50.rect[0]
    );
    assert!(
        at_50.opacity > at_0.opacity && at_50.opacity < 1.0,
        "opacity fades in during slide: {}",
        at_50.opacity
    );

    assert!(rt.frame(0.05), "still sliding at 100 ms");
    let at_100 = live_card(&rt).expect("card at 100 ms");
    assert!(
        at_100.rect[0] > at_50.rect[0] && at_100.rect[0] < target_x,
        "card must keep advancing rightward at 100 ms: at_50={} at_100={} target={target_x}",
        at_50.rect[0],
        at_100.rect[0]
    );

    rt.frame(0.06);
    let settled = live_card(&rt).expect("card settled at 160 ms");
    assert!(
        (settled.rect[0] - target_x).abs() < 0.1,
        "card must settle at target_x after 150 ms: rect={:?} target={:?}",
        settled.rect,
        settled.target
    );
    assert!(
        (settled.opacity - 1.0).abs() < 1e-3,
        "settled opacity must be 1.0, got {}",
        settled.opacity
    );
    assert!(!settled.moving, "settled card must not report moving");
    assert!(
        !rt.frame(1.0 / 60.0),
        "no lingering animation frames after 150 ms slide settles"
    );

    // Hit-testing on the card while mid-slide must remain clickable without clipping.
    let mut rt_hit = slide_runtime(true, false);
    rt_hit.update(|s, _| {
        s.peek
            .open("files", EntryId::new(1), Origin::Hover, left_tile, vp);
    });
    rt_hit.frame(0.0);
    rt_hit.frame(0.05);
    let mid = live_card(&rt_hit).expect("card mid-slide");
    let cx = mid.rect[0] + mid.rect[2] * 0.5;
    let cy = mid.rect[1] + mid.rect[3] * 0.5;
    rt_hit.pointer_down(cx, cy);
    rt_hit.pointer_up(cx, cy);
    rt_hit.frame(1.0 / 60.0);
    assert_eq!(
        rt_hit.state.opened,
        vec![EntryId::new(1)],
        "card must accept clicks mid-slide"
    );
}

#[test]
fn opening_left_of_anchor_slides_leftward_over_150_ms() {
    let vp = Rect::new(0.0, 0.0, 800.0, 600.0);
    let right_tile = Rect::new(640.0, 100.0, 120.0, 96.0);
    let mut rt = slide_runtime(true, false);

    rt.update(|s, _| {
        assert_eq!(
            s.peek
                .open("files", EntryId::new(2), Origin::Hover, right_tile, vp),
            Change::Opened
        );
    });
    assert_eq!(rt.state.peek.placement().unwrap().side, Side::Left);

    assert!(rt.frame(0.0), "slide animation should be active on frame 0");
    let at_0 = live_card(&rt).expect("card mounted");
    let target_x = at_0.target[0];
    assert!(
        at_0.rect[0] > target_x + 8.0,
        "Side::Left must start to the right of its final position to slide leftward: rect={:?} target={:?}",
        at_0.rect,
        at_0.target
    );

    assert!(rt.frame(0.05), "still sliding at 50 ms");
    let at_50 = live_card(&rt).expect("card at 50 ms");
    assert!(
        at_50.rect[0] < at_0.rect[0] && at_50.rect[0] > target_x,
        "card must advance leftward at 50 ms: start={} at_50={} target={target_x}",
        at_0.rect[0],
        at_50.rect[0]
    );

    assert!(rt.frame(0.05), "still sliding at 100 ms");
    let at_100 = live_card(&rt).expect("card at 100 ms");
    assert!(
        at_100.rect[0] < at_50.rect[0] && at_100.rect[0] > target_x,
        "card must keep advancing leftward at 100 ms: at_50={} at_100={} target={target_x}",
        at_50.rect[0],
        at_100.rect[0]
    );

    rt.frame(0.06);
    let settled = live_card(&rt).expect("card settled at 160 ms");
    assert!(
        (settled.rect[0] - target_x).abs() < 0.1 && (settled.opacity - 1.0).abs() < 1e-3,
        "card must settle at target_x after 150 ms: rect={:?} target={:?} op={}",
        settled.rect,
        settled.target,
        settled.opacity
    );
    assert!(!rt.frame(1.0 / 60.0), "no lingering frames after settle");
}

#[test]
fn opening_over_viewport_edge_slides_rightward_over_150_ms() {
    let vp = Rect::new(0.0, 0.0, 800.0, 600.0);
    let list_row = Rect::new(0.0, 100.0, 760.0, 28.0);
    let mut rt = slide_runtime(true, false);

    rt.update(|s, _| {
        assert_eq!(
            s.peek
                .open("files", EntryId::new(3), Origin::Keyboard, list_row, vp),
            Change::Opened
        );
    });
    assert_eq!(rt.state.peek.placement().unwrap().side, Side::Over);

    assert!(rt.frame(0.0));
    let at_0 = live_card(&rt).expect("card mounted");
    let target_x = at_0.target[0];
    assert!(
        at_0.rect[0] < target_x - 8.0,
        "Side::Over must slide rightward matching main's fallback SlideRight: rect={:?} target={:?}",
        at_0.rect,
        at_0.target
    );

    assert!(rt.frame(0.05));
    let at_50 = live_card(&rt).expect("card at 50 ms");
    assert!(at_50.rect[0] > at_0.rect[0] && at_50.rect[0] < target_x);

    rt.frame(0.11);
    let settled = live_card(&rt).expect("card settled");
    assert!((settled.rect[0] - target_x).abs() < 0.1);
    assert!(!rt.frame(1.0 / 60.0));
}

#[test]
fn reduced_motion_and_disabled_animations_skip_slide_and_snap_immediately() {
    let vp = Rect::new(0.0, 0.0, 800.0, 600.0);
    let cases = [
        (
            "look.animations = false, right",
            false,
            false,
            Rect::new(40.0, 100.0, 120.0, 96.0),
        ),
        (
            "look.animations = false, left",
            false,
            false,
            Rect::new(640.0, 100.0, 120.0, 96.0),
        ),
        (
            "system reduced motion, right",
            true,
            true,
            Rect::new(40.0, 100.0, 120.0, 96.0),
        ),
        (
            "system reduced motion, left",
            true,
            true,
            Rect::new(640.0, 100.0, 120.0, 96.0),
        ),
    ];

    for (label, animations, system_reduced, item) in cases {
        let mut rt = slide_runtime(animations, system_reduced);
        rt.update(|s, _| {
            assert_eq!(
                s.peek
                    .open("files", EntryId::new(1), Origin::Hover, item, vp),
                Change::Opened
            );
        });
        let animating = rt.frame(0.0);
        let card = live_card(&rt).expect(label);
        assert!(
            (card.rect[0] - card.target[0]).abs() < 0.1,
            "{label}: must snap immediately to target_x, rect={:?} target={:?}",
            card.rect,
            card.target
        );
        assert!(
            (card.opacity - 1.0).abs() < 1e-3,
            "{label}: must mount at full opacity, got {}",
            card.opacity
        );
        assert!(!card.moving, "{label}: must not report moving");
        assert!(
            !animating && !rt.frame(1.0 / 60.0),
            "{label}: must not schedule slide or fade frames"
        );

        rt.update(|s, _| {
            assert!(s.peek.close());
        });
        rt.frame(0.0);
        rt.frame(1.0 / 60.0);
        let key = card_key("files");
        assert!(
            rt.elements()
                .iter()
                .all(|el| el.key.as_deref() != Some(key.as_str())),
            "{label}: closing must unmount immediately without lingering exit"
        );
        assert!(!rt.frame(1.0 / 60.0), "{label}: idle after close");
    }
}

#[test]
fn switching_folders_and_closing_settle_cleanly_without_duplicate_cards() {
    let vp = Rect::new(0.0, 0.0, 800.0, 600.0);
    let left_tile = Rect::new(40.0, 100.0, 120.0, 96.0);
    let right_tile = Rect::new(640.0, 100.0, 120.0, 96.0);
    let key = card_key("files");
    let mut rt = slide_runtime(true, false);

    rt.update(|s, _| {
        s.peek
            .open("files", EntryId::new(1), Origin::Hover, left_tile, vp);
    });
    rt.frame(0.0);
    rt.frame(0.16);
    assert!(!rt.frame(1.0 / 60.0));

    // Step directly from folder 1 (Right) to folder 2 (Left) while open.
    rt.update(|s, _| {
        assert_eq!(
            s.peek
                .open("files", EntryId::new(2), Origin::Hover, right_tile, vp),
            Change::Opened
        );
    });
    rt.frame(0.0);
    let live_count = rt
        .elements()
        .iter()
        .filter(|el| !el.exiting && el.key.as_deref() == Some(key.as_str()))
        .count();
    assert_eq!(
        live_count, 1,
        "switching folders must never mount duplicate cards"
    );
    for _ in 0..90 {
        if !rt.frame(1.0 / 60.0) {
            break;
        }
    }
    let switched = live_card(&rt).expect("switched card");
    let expected_x = rt.state.peek.placement().unwrap().x;
    assert!(
        (switched.rect[0] - expected_x).abs() < 0.5,
        "switched card must settle at folder 2's placement {expected_x}, got {:?}",
        switched.rect
    );
    assert!(!rt.frame(1.0 / 60.0), "idle after switch settles");

    // Closing plays the 150 ms exit and unmounts cleanly.
    rt.update(|s, _| {
        assert!(s.peek.close());
    });
    assert!(rt.frame(0.0), "close starts exit animation");
    rt.frame(0.16);
    rt.frame(1.0 / 60.0);
    assert!(
        rt.elements()
            .iter()
            .all(|el| el.key.as_deref() != Some(key.as_str())),
        "card must unmount cleanly after 150 ms exit"
    );
    assert!(!rt.frame(1.0 / 60.0), "no lingering frames after close");
}

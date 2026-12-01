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

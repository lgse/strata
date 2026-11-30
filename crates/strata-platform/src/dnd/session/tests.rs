// SPDX-License-Identifier: MIT

use std::cell::Cell;

use super::super::api::{DragItem, DropTarget};
use super::*;

fn step(phase: Phase, x: f32, cancelled: bool) -> Step {
    Step {
        phase,
        at: [x, 10.0],
        cancelled,
    }
}

#[test]
fn a_press_starts_a_drag_past_the_threshold_and_not_before() {
    let mut g = Guard::default();
    assert_eq!(g.phase(step(Phase::Down, 10.0, false), 8.0), Decision::Pass);
    assert_eq!(
        g.phase(step(Phase::Move, 18.0, false), 8.0),
        Decision::Pass,
        "8 pt is a press"
    );
    assert_eq!(
        g.phase(step(Phase::Move, 18.5, false), 8.0),
        Decision::Start
    );
}

#[test]
fn on_wayland_the_cancelled_up_is_swallowed() {
    let mut g = Guard::default();
    g.phase(step(Phase::Down, 0.0, false), 8.0);
    assert_eq!(
        g.phase(step(Phase::Move, 20.0, false), 8.0),
        Decision::Start
    );
    assert!(g.started(Release::CancelPointer));
    assert_eq!(g.phase(step(Phase::Move, 30.0, false), 8.0), Decision::Own);
    assert_eq!(g.phase(step(Phase::Up, 30.0, true), 8.0), Decision::Own);
    assert_eq!(
        g.phase(step(Phase::Move, 40.0, false), 8.0),
        Decision::Pass,
        "no press"
    );
    assert_eq!(g.phase(step(Phase::Down, 40.0, false), 8.0), Decision::Pass);
}

#[test]
fn on_x11_a_cancelled_up_cancels_the_drag_and_a_real_one_drops_it() {
    let mut g = Guard::default();
    g.phase(step(Phase::Down, 0.0, false), 8.0);
    g.started(Release::RealUp);
    assert_eq!(
        g.phase(step(Phase::Up, 30.0, false), 8.0),
        Decision::Released
    );
    g.phase(step(Phase::Down, 0.0, false), 8.0);
    g.started(Release::RealUp);
    assert_eq!(g.phase(step(Phase::Up, 30.0, true), 8.0), Decision::Cancel);
}

struct S {
    refuse: Cell<bool>,
}

fn s() -> S {
    S {
        refuse: Cell::new(false),
    }
}

fn offer(mimes: &[&str], actions: Actions) -> DropOffer {
    DropOffer {
        mimes: mimes.iter().map(|m| (*m).to_owned()).collect(),
        actions,
        local: false,
        mods: None,
        serial: 1,
        peeked: Vec::new(),
    }
}

fn uri_target() -> DropTarget<S> {
    DropTarget::new(|_: &mut S, _, _| {})
}

const PATH: &str = "#0/pane/#0/row/#0/label";

#[test]
fn a_target_that_doesnt_take_the_drag_passes_it_out() {
    let mut r = Registry::<S>::default();
    r.put("pane", uri_target());
    r.put("row", uri_target().mime_types(&["image/png"]));
    let o = offer(&["text/uri-list"], Actions::COPY | Actions::MOVE);
    assert_eq!(
        land(&r, Some(PATH), &s(), &o, None, None),
        Landing::Accepting {
            key: "pane".into(),
            action: DragAction::Copy,
            accept: "text/uri-list".into()
        }
    );
}

#[test]
fn a_target_with_on_reject_stops_what_it_refuses() {
    let mut r = Registry::<S>::default();
    r.put("pane", uri_target());
    r.put(
        "row",
        uri_target()
            .action(|s: &S, _, _| (!s.refuse.get()).then_some(DragAction::Move))
            .on_reject(|_: &mut S, _, _| {}),
    );
    let o = offer(&["text/uri-list"], Actions::COPY | Actions::MOVE);
    let st = s();
    assert!(matches!(
        land(&r, Some(PATH), &st, &o, None, None),
        Landing::Accepting { ref key, action: DragAction::Move, .. } if key == "row"
    ));
    st.refuse.set(true);
    assert_eq!(
        land(&r, Some(PATH), &st, &o, None, None),
        Landing::Rejecting { key: "row".into() }
    );
}

#[test]
fn modifiers_choose_the_action_where_they_are_known() {
    let mut r = Registry::<S>::default();
    r.put("pane", uri_target());
    let o = offer(&["text/uri-list"], Actions::COPY | Actions::MOVE);
    let shift = Some(Mods {
        shift: true,
        ..Mods::default()
    });
    assert!(matches!(
        land(&r, Some(PATH), &s(), &o, None, shift),
        Landing::Accepting {
            action: DragAction::Move,
            ..
        }
    ));
}

#[test]
fn a_local_payload_of_the_targets_type_lands_by_its_token() {
    let mut r = Registry::<S>::default();
    r.put("pane", uri_target().mime_types::<&str>(&[]).local::<u32>());
    let item = DragItem::new().local(7u32);
    let payload = item.local.expect("payload");
    let o = offer(&[], Actions::COPY);
    assert_eq!(
        land(&r, Some(PATH), &s(), &o, Some(("tok", &payload)), None),
        Landing::Accepting {
            key: "pane".into(),
            action: DragAction::Copy,
            accept: "tok".into()
        }
    );
    // Another type of payload: nothing to read, so nowhere.
    let other: Rc<dyn Any> = Rc::new("text");
    assert_eq!(
        land(&r, Some(PATH), &s(), &o, Some(("tok", &other)), None),
        Landing::Nowhere
    );
}

#[test]
fn source_actions_unknown_yet_negotiate_as_copy() {
    let mut r = Registry::<S>::default();
    r.put("pane", uri_target());
    let o = offer(&["text/uri-list"], Actions::NONE);
    assert!(matches!(
        land(&r, Some(PATH), &s(), &o, None, None),
        Landing::Accepting {
            action: DragAction::Copy,
            ..
        }
    ));
}

#[test]
fn cancel_pointer_is_requested_only_for_a_wayland_press_seen() {
    let mut g = Guard::default();
    assert!(
        !g.started(Release::CancelPointer),
        "no press seen: an app's own start_drag"
    );
    let mut g = Guard::default();
    g.phase(step(Phase::Down, 0.0, false), 8.0);
    assert!(g.started(Release::CancelPointer));
    let mut g = Guard::default();
    g.phase(step(Phase::Down, 0.0, false), 8.0);
    assert!(!g.started(Release::RealUp), "X11 keeps the capture");
}

#[test]
fn a_target_asking_by_point_hears_where_the_drag_is() {
    let mut r = Registry::<S>::default();
    let rect = r.put(
        "row",
        uri_target().action_at(|_: &S, _, _, p| (p.x < 50.0).then_some(DragAction::Move)),
    );
    rect.set([100.0, 20.0, 200.0, 40.0]);
    let o = offer(&["text/uri-list"], Actions::COPY | Actions::MOVE);
    assert!(matches!(
        land_at(&r, Some(PATH), &s(), &o, None, None, Some((130.0, 30.0))),
        Landing::Accepting {
            action: DragAction::Move,
            ..
        }
    ));
    assert_eq!(
        land_at(&r, Some(PATH), &s(), &o, None, None, Some((180.0, 30.0))),
        Landing::Nowhere,
        "80 pt into the row: refused"
    );
}

#[test]
fn unnarrowed_offer_lets_target_switch_between_copy_and_move_as_modifiers_change() {
    let mut r = Registry::<S>::default();
    r.put(
        "row",
        uri_target().action(|_: &S, _, mods| {
            let mods = mods.unwrap_or_default();
            if mods.ctrl {
                Some(DragAction::Copy)
            } else {
                Some(DragAction::Move)
            }
        }),
    );
    let ctrl = Some(Mods {
        ctrl: true,
        ..Mods::default()
    });
    let plain = Some(Mods::default());
    let shift = Some(Mods {
        shift: true,
        ..Mods::default()
    });

    // Offering both COPY and MOVE lets the target switch from Copy (Ctrl held) to Move (released).
    let both = offer(&["text/uri-list"], Actions::COPY | Actions::MOVE);
    assert!(matches!(
        land(&r, Some(PATH), &s(), &both, None, ctrl),
        Landing::Accepting {
            action: DragAction::Copy,
            ..
        }
    ));
    assert!(matches!(
        land(&r, Some(PATH), &s(), &both, None, plain),
        Landing::Accepting {
            action: DragAction::Move,
            ..
        }
    ));

    // And a default (cross-device Copy) target switches from Move (Shift held) to Copy (released).
    let mut cross = Registry::<S>::default();
    cross.put(
        "row",
        uri_target().action(|_: &S, _, mods| {
            let mods = mods.unwrap_or_default();
            if mods.shift {
                Some(DragAction::Move)
            } else {
                Some(DragAction::Copy)
            }
        }),
    );
    assert!(matches!(
        land(&cross, Some(PATH), &s(), &both, None, shift),
        Landing::Accepting {
            action: DragAction::Move,
            ..
        }
    ));
    assert!(matches!(
        land(&cross, Some(PATH), &s(), &both, None, plain),
        Landing::Accepting {
            action: DragAction::Copy,
            ..
        }
    ));
}

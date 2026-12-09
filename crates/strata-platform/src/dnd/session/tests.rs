// SPDX-License-Identifier: MIT

use std::cell::Cell;

use super::super::api::{DragItem, DropTarget};
use super::*;

const PATH: &str = "#0/pane/#0/row/#0/label";

struct S(Cell<bool>);

fn step(phase: Phase, x: f32, cancelled: bool) -> Step {
    Step {
        phase,
        at: [x, 10.0],
        cancelled,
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

fn tgt() -> DropTarget<S> {
    DropTarget::new(|_: &mut S, _, _| {})
}

#[test]
fn guard_and_landing_fallback_reject_local_point_and_modifiers() {
    let mut g = Guard::default();
    assert!(!g.started(Release::CancelPointer));
    for (p, x, c, w) in [
        (Phase::Down, 10.0, false, Decision::Pass),
        (Phase::Move, 18.0, false, Decision::Pass),
        (Phase::Move, 18.5, false, Decision::Start),
    ] {
        assert_eq!(g.phase(step(p, x, c), 8.0), w);
    }
    assert!(g.started(Release::CancelPointer));
    for (p, x, c, w) in [
        (Phase::Move, 30.0, false, Decision::Own),
        (Phase::Up, 30.0, true, Decision::Own),
        (Phase::Move, 40.0, false, Decision::Pass),
    ] {
        assert_eq!(g.phase(step(p, x, c), 8.0), w);
    }
    let mut x = Guard::default();
    x.phase(step(Phase::Down, 0.0, false), 8.0);
    assert!(!x.started(Release::RealUp));
    assert_eq!(
        x.phase(step(Phase::Up, 30.0, false), 8.0),
        Decision::Released
    );
    x.phase(step(Phase::Down, 0.0, false), 8.0);
    x.started(Release::RealUp);
    assert_eq!(x.phase(step(Phase::Up, 30.0, true), 8.0), Decision::Cancel);

    let (st, u) = (S(Cell::new(false)), "text/uri-list");
    let both = offer(&[u], Actions::COPY | Actions::MOVE);
    let mods = |ctrl, shift| {
        Some(Mods {
            ctrl,
            shift,
            ..Mods::default()
        })
    };
    let (ctrl, shift) = (mods(true, false), mods(false, true));
    let acc = |k: &str, action, a: &str| Landing::Accepting {
        key: k.into(),
        action,
        accept: a.into(),
    };

    let mut r = Registry::<S>::default();
    r.put("pane", tgt());
    r.put("row", tgt().mime_types(&["image/png"]));
    let unk = offer(&[u], Actions::NONE);
    for (o, m, a) in [
        (&both, None, DragAction::Copy),
        (&both, shift, DragAction::Move),
        (&unk, None, DragAction::Copy),
    ] {
        assert_eq!(land(&r, Some(PATH), &st, o, None, m), acc("pane", a, u));
    }

    let row = tgt()
        .action(|s: &S, _, _| (!s.0.get()).then_some(DragAction::Move))
        .on_reject(|_: &mut S, _, _| {});
    r.put("row", row);
    assert_eq!(
        land(&r, Some(PATH), &st, &both, None, None),
        acc("row", DragAction::Move, u)
    );
    st.0.set(true);
    assert_eq!(
        land(&r, Some(PATH), &st, &both, None, None),
        Landing::Rejecting { key: "row".into() }
    );

    let mut loc = Registry::<S>::default();
    loc.put("pane", tgt().mime_types::<&str>(&[]).local::<u32>());
    let pay = DragItem::new().local(7u32).local.unwrap();
    let empty = offer(&[], Actions::COPY);
    assert_eq!(
        land(&loc, Some(PATH), &st, &empty, Some(("tok", &pay)), None),
        acc("pane", DragAction::Copy, "tok")
    );
    let wrong: Rc<dyn Any> = Rc::new("text");
    assert_eq!(
        land(&loc, Some(PATH), &st, &empty, Some(("tok", &wrong)), None),
        Landing::Nowhere
    );

    let mut pt = Registry::<S>::default();
    let act = tgt().action_at(|_: &S, _, _, p| (p.x < 50.0).then_some(DragAction::Move));
    pt.put("row", act).set([100.0, 20.0, 200.0, 40.0]);
    assert_eq!(
        land_at(&pt, Some(PATH), &st, &both, None, None, Some((130.0, 30.0))),
        acc("row", DragAction::Move, u)
    );
    assert_eq!(
        land_at(&pt, Some(PATH), &st, &both, None, None, Some((180.0, 30.0))),
        Landing::Nowhere
    );

    for (def_mv, ms, want) in [
        (true, ctrl, DragAction::Copy),
        (true, Some(Mods::default()), DragAction::Move),
        (false, shift, DragAction::Move),
        (false, Some(Mods::default()), DragAction::Copy),
    ] {
        let mut dr = Registry::<S>::default();
        let cb = move |_: &S, _: &DropOffer, m: Option<Mods>| {
            let m = m.unwrap_or_default();
            let copy = if def_mv { m.ctrl } else { !m.shift };
            Some(if copy {
                DragAction::Copy
            } else {
                DragAction::Move
            })
        };
        dr.put("row", tgt().action(cb));
        assert_eq!(
            land(&dr, Some(PATH), &st, &both, None, ms),
            acc("row", want, u)
        );
    }
}

#[test]
fn guard_x11_focus_loss_swallows_only_its_cancelled_up() {
    // (release, focus changes before the drag starts, after it starts, cancelled Up's decision)
    let cases: [(Release, &[bool], &[bool], Decision); 5] = [
        (Release::RealUp, &[], &[false], Decision::Own),
        (Release::RealUp, &[], &[], Decision::Cancel),
        (Release::RealUp, &[], &[false, true], Decision::Cancel),
        (Release::RealUp, &[false], &[], Decision::Cancel),
        (Release::CancelPointer, &[], &[false], Decision::Own),
    ];
    for (release, before, after, want) in cases {
        let mut g = Guard::default();
        g.phase(step(Phase::Down, 0.0, false), 8.0);
        before.iter().for_each(|f| g.window_focus(*f));
        g.started(release);
        after.iter().for_each(|f| g.window_focus(*f));
        assert_eq!(g.phase(step(Phase::Up, 30.0, true), 8.0), want);
        // The next drag's Escape cancels again.
        g.phase(step(Phase::Down, 0.0, false), 8.0);
        g.started(release);
        let again = if release == Release::RealUp {
            Decision::Cancel
        } else {
            Decision::Own
        };
        assert_eq!(g.phase(step(Phase::Up, 30.0, true), 8.0), again);
    }
}

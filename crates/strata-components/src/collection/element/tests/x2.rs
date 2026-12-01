// SPDX-License-Identifier: MIT

use std::cell::RefCell;

use rune::{Cx, El, Env, Mods, Runtime};
use strata_kit::look::Look;

use super::fixture::FastSource;
use crate::collection::element::{Collection, CollectionState, Intent};
use crate::collection::pointer::PointerIntent;
use crate::contract::{
    Dnd, DropAction, DropActions, DropHover, DropOffer, DropZone, EntryId, Point, URI_LIST,
};

const SCOPE: &str = "pane";

struct Host {
    src: FastSource,
    coll: CollectionState,
    look: Look,
    phases: Vec<(rune::Phase, String)>,
    taking: bool,
    began: usize,
    intents: Vec<String>,
    overs: Vec<Option<Point>>,
}

thread_local! {
    static ZONES: RefCell<Vec<(String, DropZone<Host>)>> = const { RefCell::new(Vec::new()) };
}

fn view(s: &Host, _: &mut Cx<Host>) -> El {
    let binder = Dnd::custom_keyed(
        |el, key, zone| {
            ZONES.with(|z| {
                let mut z = z.borrow_mut();
                z.retain(|(k, _)| k != key.key());
                z.push((key.key().to_owned(), zone));
            });
            el
        },
        |el, _, _| el,
    );
    let c = Collection::new(
        SCOPE,
        |s: &Host| (&s.src, &s.coll),
        |s: &mut Host| (&s.src, &mut s.coll),
        |s: &Host| &s.look,
        |_: &Host| 1,
    )
    .dnd(binder)
    .on_drop(|_: &mut Host, _, _, _| {})
    .drop_action(|_: &Host, target, offer, mods| match target {
        Some(id) if id == EntryId::new(0) => None,
        Some(_) if mods.ctrl => Some(DropAction::Copy),
        Some(_) => Some(DropAction::Move),
        None if offer.local => None,
        None => Some(DropAction::Copy),
    })
    .on_drag_over(|s: &mut Host, at, _| {
        s.overs.push(at);
        false
    })
    .on_drag_phase(|s: &mut Host, d, key, _| {
        s.phases.push((d.phase, key.to_owned()));
        s.taking
    })
    .on_intent(|s: &mut Host, intent, _| {
        if let Intent::BeginDrag { .. } = intent {
            s.began += 1;
            s.taking = true;
        }
        s.intents.push(format!("{intent:?}"));
    });
    rune::col().size(400.0, 300.0).child(c.build(s))
}

fn runtime() -> Runtime<Host> {
    let mut coll = CollectionState::new();
    coll.controllers.pointer = Some(Box::new(PointerIntent::new()));
    let host = Host {
        src: FastSource::new(30),
        coll,
        look: Look::fallback(false),
        phases: Vec::new(),
        taking: false,
        began: 0,
        intents: Vec::new(),
        overs: Vec::new(),
    };
    let mut rt = Runtime::new(host, view, (400.0, 300.0), Env::new(false, 1.0));
    rt.frame(0.0);
    rt.frame(1.0 / 60.0);
    rt
}

fn on_icon(rt: &Runtime<Host>, key: &str) -> (f32, f32) {
    let [x, y, _, h] = rt
        .elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some(key))
        .unwrap()
        .visible;
    (x + 20.0, y + h / 2.0)
}

fn zone(key: &str) -> DropZone<Host> {
    ZONES.with(|z| {
        z.borrow()
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, z)| z.clone())
            .unwrap()
    })
}

fn pointer_at(y: f32) -> rune::PointerEvent {
    let mut e = rune::PointerEvent::default();
    (e.x, e.y, e.window_x, e.window_y) = (20.0, y, 20.0, y);
    e
}

#[test]
fn drag_phase_hook_and_drop_action_routing() {
    // Taken release after drag suppresses click & tags scope; taken release cancels click; taken moves block drag.
    let mut rt = runtime();
    let (x, y) = on_icon(&rt, "row-3");
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.frame(1.0 / 60.0);
    for dy in [30.0, 60.0] {
        rt.pointer_move(x, y + dy);
        rt.frame(1.0 / 60.0);
    }
    rt.pointer_up(x, y + 60.0);
    rt.frame(1.0 / 60.0);
    assert!(rt.state.began == 1 && rt.state.phases.iter().all(|(_, k)| k == SCOPE));
    assert_eq!(
        rt.state.phases.first().map(|p| p.0),
        Some(rune::Phase::Down)
    );
    assert_eq!(rt.state.phases.last().map(|p| p.0), Some(rune::Phase::Up));
    assert!(!rt.state.intents.iter().any(|i| i.starts_with("Clicked")));

    let mut rt = runtime();
    let (x, y) = on_icon(&rt, "row-4");
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.frame(1.0 / 60.0);
    rt.state.taking = true;
    rt.pointer_move(x, y + 40.0);
    rt.pointer_up(x, y + 40.0);
    rt.frame(1.0 / 60.0);
    assert!(rt.state.began == 0 && !rt.state.intents.iter().any(|i| i.starts_with("Clicked")));
    rt.state.taking = false;
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(1.0 / 60.0);
    assert!(rt.state.intents.iter().any(|i| i.starts_with("Clicked")));

    // Drop action selection, refused row highlight clearing, and URI vs non-URI drag-over routing.
    let mut rt = runtime();
    let files = DropOffer::new(vec![URI_LIST.into()], DropActions::COPY | DropActions::MOVE);
    let plain = Mods::default();
    let ctrl = Mods {
        ctrl: true,
        ..plain
    };
    assert_eq!(zone("row-0").choose(&rt.state, &files, plain), None);
    assert_eq!(
        zone("row-10").choose(&rt.state, &files, plain),
        Some(DropAction::Move)
    );
    assert_eq!(
        zone("row-10").choose(&rt.state, &files, ctrl),
        Some(DropAction::Copy)
    );
    assert_eq!(
        zone(SCOPE).choose(&rt.state, &files, plain),
        Some(DropAction::Copy)
    );
    assert_eq!(
        zone(SCOPE).choose(&rt.state, &files.clone().local(true), plain),
        None
    );

    let refused = zone("row-0");
    assert!(refused.rejects());
    rt.update(|s, tx| {
        refused.hover(s, DropHover::Accepting, &files, tx);
        refused.reject(s, files.clone(), tx);
    });
    rt.frame(1.0 / 60.0);
    assert_eq!(rt.state.coll.drop_over(), None);

    let text = DropOffer::new(vec!["text/plain".into()], DropActions::COPY);
    let image = DropOffer::new(vec!["image/png".into()], DropActions::COPY);
    for (key, hover) in [
        ("row-0", DropHover::Rejecting),
        ("row-10", DropHover::Accepting),
        (SCOPE, DropHover::Rejecting),
    ] {
        let z = zone(key);
        rt.state.overs.clear();
        rt.update(|s, tx| {
            z.hover(s, hover, &files, tx);
            z.moved(s, pointer_at(280.0), tx);
            z.hover(s, DropHover::Left, &files, tx);
        });
        rt.frame(1.0 / 60.0);
        assert!(
            rt.state.overs.contains(&Some(Point::new(20.0, 280.0)))
                && rt.state.overs.last() == Some(&None)
        );
        for non_uri in [&text, &image] {
            rt.state.overs.clear();
            rt.update(|s, tx| {
                z.hover(s, hover, non_uri, tx);
                z.moved(s, pointer_at(280.0), tx);
                z.hover(s, DropHover::Left, non_uri, tx);
            });
            assert!(rt.state.overs.iter().all(Option::is_none));
        }
    }
}

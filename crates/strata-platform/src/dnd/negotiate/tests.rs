// SPDX-License-Identifier: MIT

use rune::Mods;

use super::*;

const CM: Actions = Actions::COPY.union(Actions::MOVE);
const ML: Actions = Actions::MOVE.union(Actions::LINK);
const ALL: Actions = CM.union(Actions::LINK).union(Actions::ASK);

fn m(ctrl: bool, shift: bool) -> Mods {
    Mods {
        ctrl,
        shift,
        ..Mods::default()
    }
}

#[test]
fn drop_and_proposed_action_negotiation() {
    use DragAction::{Ask, Copy, Link, Move};
    let (mc, ms, mcs, m0) = (
        m(true, false),
        m(false, true),
        m(true, true),
        m(false, false),
    );
    for (pick, src, mods, want) in [
        (None, ALL, Some(mc), Some(Copy)),
        (None, ALL, Some(ms), Some(Move)),
        (None, ALL, Some(mcs), Some(Link)),
        (None, Actions::COPY, Some(ms), Some(Copy)),
        (None, CM, Some(mcs), Some(Copy)),
        (None, ALL, Some(m0), Some(Copy)),
        (None, ALL, None, Some(Copy)),
        (None, ML, None, Some(Move)),
        (None, Actions::ASK, None, None),
        (None, Actions::NONE, None, None),
        (Some(Some(Move)), ALL, Some(mc), Some(Move)),
        (Some(Some(Ask)), ALL, None, Some(Ask)),
        (Some(None), ALL, None, None),
        (Some(Some(Ask)), CM, Some(ms), Some(Move)),
    ] {
        assert_eq!(
            drop_action(pick, src, mods),
            want,
            "{pick:?} {src:?} {mods:?}"
        );
    }

    for (src, mods, want) in [
        (CM, mc, Some(Copy)),
        (CM, m0, Some(Copy)),
        (CM, ms, Some(Move)),
        (ALL, mcs, Some(Link)),
        (Actions::COPY, ms, Some(Copy)),
        (Actions::MOVE, mc, Some(Move)),
    ] {
        assert_eq!(proposed_action(src, mods), want, "{src:?} {mods:?}");
    }
}

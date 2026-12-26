// SPDX-License-Identifier: MIT

use super::*;

#[test]
fn a_drag_out_ends_once_and_moved_only_on_a_standing_move_action() {
    use SrcEvent::{Action, Cancelled, Dropped, Finished, Target};
    let moved = Action(Some(DragAction::Move));
    for (heard, want) in [
        (
            vec![Target(true), moved, Dropped, Finished],
            DragOutcome::Moved,
        ),
        (
            vec![Action(Some(DragAction::Link)), Dropped, Finished],
            DragOutcome::Linked,
        ),
        // No action was ever chosen, or the compositor took the move back before the drop.
        (vec![Target(true), Dropped, Finished], DragOutcome::Copied),
        (
            vec![moved, Action(None), Dropped, Finished],
            DragOutcome::Copied,
        ),
        (vec![moved, Dropped, Cancelled], DragOutcome::Cancelled),
        (vec![moved, Cancelled], DragOutcome::Cancelled),
    ] {
        let mut state = OutState::default();
        let outcomes: Vec<_> = heard.iter().filter_map(|ev| state.on(*ev)).collect();
        assert_eq!(outcomes, [want], "{heard:?}");
        // Whatever a compositor sends after the end, the drag does not end twice.
        for late in [Finished, Cancelled, moved] {
            assert_eq!(state.on(late), None, "{heard:?} then {late:?}");
        }
    }
}

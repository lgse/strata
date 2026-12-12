// SPDX-License-Identifier: MIT

use super::super::{Holds, keeps_armed_chord};

/// The footer rule `hear` applies to every press before the stages run: an
/// armed chord survives only where the 10xer key domain still owns the press —
/// the listing (`holds == None`, in view or nowhere) — and the footer prompt,
/// visible or focused. Every other owner of the keyboard cancels it.
#[test]
fn armed_chord_survives_only_over_the_listing_and_the_prompt() {
    // (holds, listing, prompt_visible, survives)
    let rows = [
        // No owner: the listing keeps the chord, prompt or not.
        (None, true, false, true),
        (None, true, true, true),
        // Other chrome — the sidebar, the header — cancels it, unless a footer
        // prompt is still open.
        (None, false, false, false),
        (None, false, true, true),
        // The focused footer prompt keeps the chord wherever the press lands.
        (Some(Holds::Prompt), true, false, true),
        (Some(Holds::Prompt), true, true, true),
        (Some(Holds::Prompt), false, false, true),
        (Some(Holds::Prompt), false, true, true),
        // Every other owner takes the key for its own input and cancels.
        (Some(Holds::Field), true, false, false),
        (Some(Holds::Field), true, true, false),
        (Some(Holds::Field), false, false, false),
        (Some(Holds::Field), false, true, false),
        (Some(Holds::Filter), true, false, false),
        (Some(Holds::Filter), true, true, false),
        (Some(Holds::Filter), false, false, false),
        (Some(Holds::Filter), false, true, false),
        (Some(Holds::Location), true, false, false),
        (Some(Holds::Location), true, true, false),
        (Some(Holds::Location), false, false, false),
        (Some(Holds::Location), false, true, false),
        (Some(Holds::Edit), true, false, false),
        (Some(Holds::Edit), true, true, false),
        (Some(Holds::Edit), false, false, false),
        (Some(Holds::Edit), false, true, false),
        (Some(Holds::Menu), true, false, false),
        (Some(Holds::Menu), true, true, false),
        (Some(Holds::Menu), false, false, false),
        (Some(Holds::Menu), false, true, false),
        (Some(Holds::Modal { field: false }), true, false, false),
        (Some(Holds::Modal { field: false }), true, true, false),
        (Some(Holds::Modal { field: false }), false, false, false),
        (Some(Holds::Modal { field: false }), false, true, false),
        (Some(Holds::Modal { field: true }), true, false, false),
        (Some(Holds::Modal { field: true }), true, true, false),
        (Some(Holds::Modal { field: true }), false, false, false),
        (Some(Holds::Modal { field: true }), false, true, false),
        (Some(Holds::Popover), true, false, false),
        (Some(Holds::Popover), true, true, false),
        (Some(Holds::Popover), false, false, false),
        (Some(Holds::Popover), false, true, false),
    ];
    for (holds, listing, prompt_visible, survives) in rows {
        assert_eq!(
            keeps_armed_chord(holds, listing, prompt_visible),
            survives,
            "{holds:?} in the listing ({listing}) with the prompt visible ({prompt_visible})"
        );
    }
}
